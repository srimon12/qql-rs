//! Typed `--where` handling shared by COUNT, FACET, and scroll.
//!
//! The clause is parsed once into a plan-layer [`FilterExpression`] and that
//! typed filter is sent with every request, so user text is never spliced
//! into a second QQL statement.

use std::error::Error;

use qql_core::ast::Stmt;
use qql_core::parser::Parser;
use qql_plan::filter::top_level_filter;
use qql_plan::types::FilterExpression;

use crate::dump::format_ident;

/// Strip an optional leading `WHERE` keyword (any case) from a user clause.
///
/// Only a whole keyword is removed: `whereabouts = 'x'` stays intact.
pub fn where_predicate(clause: &str) -> &str {
    let trimmed = clause.trim();
    let Some(head) = trimmed.get(..5) else {
        return trimmed;
    };
    if !head.eq_ignore_ascii_case("where") {
        return trimmed;
    }
    let rest = &trimmed[5..];
    match rest.chars().next() {
        None => "",
        Some(c) if c.is_whitespace() || c == '(' => rest.trim(),
        Some(_) => trimmed,
    }
}

/// Parse a user `--where` fragment into a plan-layer filter.
pub fn parse_where_filter(
    collection: &str,
    where_clause: &str,
) -> Result<FilterExpression, Box<dyn Error>> {
    let clause = where_predicate(where_clause);
    if clause.is_empty() {
        return Err("WHERE clause is empty".into());
    }
    let sql = format!(
        "SCROLL FROM {} WHERE {} LIMIT 1;",
        format_ident(collection),
        clause
    );
    match Parser::parse(&sql)? {
        Stmt::Scroll(scroll) => {
            let filter = scroll
                .filter
                .ok_or("WHERE clause produced no filter expression")?;
            Ok(top_level_filter(&filter)?)
        }
        _ => Err("internal error: expected SCROLL while parsing WHERE".into()),
    }
}

/// Parse `--where` when present.
pub fn optional_where_filter(
    collection: &str,
    where_clause: Option<&str>,
) -> Result<Option<FilterExpression>, Box<dyn Error>> {
    where_clause
        .map(|clause| parse_where_filter(collection, clause))
        .transpose()
}
