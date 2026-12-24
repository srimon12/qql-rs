pub(crate) mod expr;
pub(crate) mod expr_advanced;
pub(crate) mod expr_input;
pub(crate) mod pipeline;

use super::{AstLowerer, ascii_equal};
use crate::ast::{
    Cte, GroupLookup, GroupSpec, PageSpec, QueryCollection, QueryOutput, QueryStmt, Stmt,
    VectorKind, VectorTarget,
};
use crate::error::QqlError;
use crate::token::TokenKind;
use alloc::boxed::Box;
use alloc::vec::Vec;
use pipeline::{
    attach_pipeline, expand_using_hybrid, validate_common_clauses, validate_prefetch_references,
};

impl<'a> AstLowerer<'a> {
    pub fn parse_query(&mut self) -> Result<Stmt, QqlError> {
        self.expect(TokenKind::Query)?;
        self.parse_query_stmt(true, &[])
            .map(Box::new)
            .map(Stmt::Query)
    }

    pub fn parse_query_with_cte(&mut self) -> Result<Stmt, QqlError> {
        self.expect(TokenKind::With)?;
        let ctes = self.parse_ctes()?;
        self.expect(TokenKind::Query)?;
        let mut query = self.parse_query_stmt(true, &ctes)?;
        // The definitions live on the statement; every nested reference
        // (CTE bodies, inline PREFETCH sub-queries) resolves against this
        // list or the prefix visible at its definition site. Storing the
        // list once keeps the AST linear in the number of CTEs.
        query.ctes = ctes;
        Ok(Stmt::Query(Box::new(query)))
    }

    /// Parse a `QUERY` body. `ctes` is the *visible scope*: the CTEs defined
    /// before this point, consulted (and never copied) when validating
    /// `PREFETCH (name)` references. Only the top-level caller attaches
    /// definitions to the returned `QueryStmt`.
    fn parse_query_stmt(&mut self, top_level: bool, ctes: &[Cte]) -> Result<QueryStmt, QqlError> {
        let expression_span = self.peek()?.span;
        let mut expression = self.parse_query_expression()?;

        let (collection, collection_span) = if self.peek()?.kind == TokenKind::From {
            self.advance()?;
            let (name, span) = self.parse_identifier_with_span()?;
            (QueryCollection::Explicit(name), Some(span))
        } else if top_level {
            return Err(QqlError::validation(
                "QQL-VALIDATION-FROM",
                "top-level QUERY requires FROM <collection>",
                Some(self.peek()?.span),
            ));
        } else {
            (QueryCollection::Inherited, None)
        };

        // USING HYBRID [DENSE n] [SPARSE n] [FUSION …]  — expands to QueryExpr::Hybrid
        // USING <name> [AS DENSE|SPARSE|MULTI|TEXT]    — single named-vector / text-field target
        let using = if self.peek()?.kind == TokenKind::Using {
            self.advance()?;
            if self.peek()?.kind == TokenKind::Hybrid {
                let hybrid_using = self.parse_hybrid_using()?;
                expand_using_hybrid(&mut expression, hybrid_using, expression_span)?;
                None
            } else {
                let name = self.parse_identifier()?;
                let (kind, multi) = if self.peek()?.kind == TokenKind::As {
                    self.advance()?;
                    match self.peek()?.kind {
                        TokenKind::Dense => {
                            self.advance()?;
                            (Some(VectorKind::Dense), false)
                        }
                        TokenKind::Sparse => {
                            self.advance()?;
                            (Some(VectorKind::Sparse), false)
                        }
                        // Payload full-text index target (native TextQuery).
                        TokenKind::Text => {
                            self.advance()?;
                            (Some(VectorKind::Text), false)
                        }
                        // Slight additive form: AS MULTI | AS MULTIVECTOR → dense multivector.
                        // Matched as bare words so we avoid a new reserved keyword.
                        _ if ascii_equal(self.peek()?.text, "MULTI")
                            || ascii_equal(self.peek()?.text, "MULTIVECTOR") =>
                        {
                            self.advance()?;
                            (Some(VectorKind::Dense), true)
                        }
                        _ => {
                            return Err(QqlError::parse(
                                "QQL-PARSE-VECTOR-KIND",
                                "USING <target> AS requires DENSE, SPARSE, MULTI, or TEXT",
                                self.peek()?.span,
                            ));
                        }
                    }
                } else {
                    (None, false)
                };
                Some(VectorTarget { name, kind, multi })
            }
        } else {
            None
        };

        let prefetch = if self.peek()?.kind == TokenKind::Prefetch {
            self.advance()?;
            self.parse_prefetch_list(ctes)?
        } else {
            Vec::new()
        };

        let filter = if self.peek()?.kind == TokenKind::Where {
            self.advance()?;
            Some(Box::new(self.parse_filter_expr()?))
        } else {
            None
        };

        let shard_key = if self.peek()?.kind == TokenKind::Shard {
            self.advance()?;
            Some(self.parse_shard_key_atom()?)
        } else {
            None
        };

        let params = if self.peek()?.kind == TokenKind::Params {
            self.advance()?;
            Some(self.parse_search_params()?)
        } else {
            None
        };

        let score_threshold = if self.peek()?.kind == TokenKind::Score {
            self.advance()?;
            self.expect(TokenKind::Threshold)?;
            Some(self.parse_numeric_literal()?)
        } else {
            None
        };

        let group = if self.peek()?.kind == TokenKind::Group {
            self.advance()?;
            self.expect(TokenKind::By)?;
            let field_span = self.peek()?.span;
            let field = self.parse_field_path()?;
            let size = if self.peek_word("SIZE")? {
                self.advance()?;
                Some(self.parse_positive_u64("group size")?)
            } else {
                None
            };
            let lookup = if self.peek()?.kind == TokenKind::Lookup {
                self.advance()?;
                self.expect(TokenKind::From)?;
                let collection = self.parse_identifier()?;
                let payload = if self.peek()?.kind == TokenKind::With
                    && self.peek_nth(1).kind == TokenKind::Payload
                {
                    self.advance()?;
                    self.advance()?;
                    Some(self.parse_payload_selector()?)
                } else {
                    None
                };
                let vectors = if self.peek()?.kind == TokenKind::With
                    && self.peek_nth(1).kind == TokenKind::Vector
                {
                    self.advance()?;
                    self.advance()?;
                    Some(self.parse_vector_selector()?)
                } else {
                    None
                };
                Some(GroupLookup {
                    collection,
                    payload,
                    vectors,
                })
            } else {
                None
            };
            Some(GroupSpec {
                field,
                field_span: Some(field_span),
                size,
                lookup,
            })
        } else {
            None
        };

        let payload = if self.peek()?.kind == TokenKind::With
            && self.peek_nth(1).kind == TokenKind::Payload
        {
            self.advance()?;
            self.advance()?;
            Some(self.parse_payload_selector()?)
        } else {
            None
        };

        let vectors =
            if self.peek()?.kind == TokenKind::With && self.peek_nth(1).kind == TokenKind::Vector {
                self.advance()?;
                self.advance()?;
                Some(self.parse_vector_selector()?)
            } else {
                None
            };

        let (limit, limit_param, limit_span) = if self.peek()?.kind == TokenKind::Limit {
            self.advance()?;
            if let Some((param, span)) = self.parse_placeholder_param()? {
                (None, Some(param), Some(span))
            } else {
                (Some(self.parse_positive_u64("LIMIT")?), None, None)
            }
        } else {
            (None, None, None)
        };

        let (offset, offset_param, offset_span) = if self.peek()?.kind == TokenKind::Offset {
            self.advance()?;
            if let Some((param, span)) = self.parse_placeholder_param()? {
                (None, Some(param), Some(span))
            } else {
                (Some(self.parse_non_negative_u64("OFFSET")?), None, None)
            }
        } else {
            (None, None, None)
        };

        if self.is_query_clause_start()? {
            return Err(QqlError::parse(
                "QQL-PARSE-CLAUSE-ORDER",
                "duplicate or out-of-order query clause",
                self.peek()?.span,
            ));
        }

        let page = PageSpec {
            limit,
            offset,
            limit_param,
            offset_param,
            limit_span,
            offset_span,
        };

        attach_pipeline(&mut expression, using, prefetch, expression_span)?;
        validate_prefetch_references(&expression, ctes, expression_span)?;
        validate_common_clauses(
            &expression,
            filter.as_deref(),
            params.as_ref(),
            score_threshold,
            group.as_ref(),
            &page,
            expression_span,
        )?;

        Ok(QueryStmt {
            ctes: Vec::new(),
            collection,
            collection_span,
            expression,
            filter,
            params,
            score_threshold,
            group,
            output: QueryOutput { payload, vectors },
            page,
            shard_key,
        })
    }

    fn parse_ctes(&mut self) -> Result<Vec<Cte>, QqlError> {
        let mut ctes = Vec::new();
        loop {
            let name_token = self.peek()?;
            let name = self.parse_identifier()?;
            if ctes
                .iter()
                .any(|cte: &Cte| cte.name.eq_ignore_ascii_case(&name))
            {
                return Err(QqlError::parse(
                    "QQL-PARSE-DUPLICATE-CTE",
                    alloc::format!("duplicate CTE '{}'", name),
                    name_token.span,
                ));
            }
            self.expect(TokenKind::As)?;
            self.expect(TokenKind::Lparen)?;
            self.expect(TokenKind::Query)?;
            // Prior-only visibility: a CTE body sees the CTEs defined before
            // it (no forward references, so resolution always terminates).
            // The prefix is a borrow, never copied into the body.
            let query = self.parse_query_stmt(false, &ctes)?;
            self.expect(TokenKind::Rparen)?;
            ctes.push(Cte {
                name,
                query: Box::new(query),
            });
            if self.peek()?.kind != TokenKind::Comma {
                break;
            }
            self.advance()?;
        }
        Ok(ctes)
    }
}
