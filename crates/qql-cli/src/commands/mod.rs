//! CLI command handlers.

mod check;
mod convert;
mod doctor;
mod dump_migrate;
mod edge;
mod lint;
mod lint_fix;
mod lint_report;
mod probe;
mod run;
mod runtime;
mod setup;
mod version;

pub use check::handle_check;
pub(crate) use convert::parse_convert_vars;
#[cfg(test)]
pub(crate) use convert::source_is_canonical;
pub use convert::{ConvertArgs, handle_convert, handle_fmt};
pub use doctor::handle_doctor;
pub use dump_migrate::{handle_dump, handle_migrate, handle_restore};
pub use edge::handle_configure_edge;
#[cfg(feature = "edge")]
pub use edge::{handle_edge_bootstrap, handle_edge_optimize};
pub use lint::handle_lint;
pub(crate) use run::print_analyze_report;
pub use run::{handle_explain, handle_explain_analyze, handle_run_smart};
pub(crate) use runtime::explain_source;
pub use runtime::{Backend, handle_connect};
pub use setup::{
    SetupOptions, handle_config_get, handle_config_path, handle_config_set, handle_config_show,
    handle_setup,
};
pub use version::handle_version;
