//! Turns rclone option descriptions into UI-neutral forms.
mod places;
mod schema;
mod validate;

pub use places::{Part, parts_of, write_parts};
pub use schema::{Field, FieldKind, Form, Values, question};
