//! Turns rclone option descriptions into UI-neutral forms.
mod schema;
mod validate;

pub use schema::{Field, FieldKind, Form, Values, question};
