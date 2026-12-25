//! The one gate every destructive action passes through.
use crate::{location::Location, options::Options, preview::Preview, two_way::Prefer};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Delete {
        from: Location,
        items: Vec<Item>,
        /// `items` is all there is in `from`.
        everything: bool,
    },
    /// Makes `to` identical to `from`, deleting everything else in `to`.
    Sync {
        from: Location,
        to: Location,
        options: Options,
        /// Changes go in both directions, and this side wins.
        both_ways: Option<Prefer>,
        /// What the person was shown. The sync may do less than this, never more.
        preview: Box<Preview>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Risk {
    /// Show every path, then ask.
    Confirm { paths: Vec<String>, note: String },
    /// As above, and the person must type this name.
    TypeName { name: String, note: String },
}

/// Proof that a person agreed to exactly this action. Only [`Action::approve`] makes one.
#[derive(Debug)]
pub struct Approved(Action);

impl Approved {
    pub fn action(&self) -> &Action {
        &self.0
    }
}

#[derive(Debug, PartialEq, thiserror::Error)]
#[error("type {0} to continue")]
pub struct NameMismatch(pub String);

impl Action {
    pub fn risk(&self) -> Risk {
        match self {
            Self::Delete {
                from,
                items,
                everything,
            } => {
                let note = if from.is_local() {
                    "These are deleted permanently. They do not go to the Recycle Bin."
                } else {
                    "Some services keep deleted files in a trash folder. Others delete them permanently."
                };
                // An unnamed item means the whole place, not something in it.
                let whole = *everything || items.iter().any(|i| i.name.is_empty());
                if from.is_root() && whole {
                    return Risk::TypeName {
                        name: from.root_name().into(),
                        note: format!("Everything in {} will be deleted. {note}", from.display()),
                    };
                }
                Risk::Confirm {
                    paths: items.iter().map(|i| from.join(&i.name).display()).collect(),
                    note: note.into(),
                }
            }
            Self::Sync {
                from,
                to,
                both_ways: Some(_),
                preview,
                ..
            } => {
                let mut note = String::from("Changes on either side are made on the other one.");
                if preview.first {
                    note = "This is the first run. Both folders get the files of the other one, \
                            and where both have a file, the version that wins replaces the other."
                        .into();
                }
                // Either side can lose files.
                let whole = [to, from].into_iter().find(|l| l.is_root());
                let both = vec![from.display(), to.display()];
                match whole {
                    Some(at) => Risk::TypeName {
                        name: at.root_name().into(),
                        note: format!("{}\n{note}", both.join("\n")),
                    },
                    None => Risk::Confirm { paths: both, note },
                }
            }
            Self::Sync { from, to, .. } => {
                let note = format!(
                    "{} will be made identical to {}. Anything that is only in {} will be deleted.",
                    to.display(),
                    from.display(),
                    to.display()
                );
                if to.is_root() {
                    Risk::TypeName {
                        name: to.root_name().into(),
                        note,
                    }
                } else {
                    Risk::Confirm {
                        paths: vec![to.display()],
                        note,
                    }
                }
            }
        }
    }

    /// Call only after the person confirmed. `typed` is what they entered, if asked.
    pub fn approve(self, typed: &str) -> Result<Approved, NameMismatch> {
        match self.risk() {
            Risk::TypeName { name, .. } if typed != name => Err(NameMismatch(name)),
            _ => Ok(Approved(self)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> Item {
        Item {
            name: name.into(),
            is_dir: true,
            size: 0,
        }
    }

    #[test]
    fn delete_shows_full_path() {
        let a = Action::Delete {
            from: Location::remote("g").join("Photos"),
            items: vec![item("2026")],
            everything: true,
        };
        assert!(matches!(a.risk(), Risk::Confirm { paths, .. } if paths == ["g:Photos/2026"]));
        assert!(a.approve("").is_ok());
    }

    #[test]
    fn purge_root_requires_typed_name() {
        let a = Action::Delete {
            from: Location::remote("work"),
            items: vec![item("a"), item("b")],
            everything: true,
        };
        assert_eq!(
            a.clone().approve("wrk").unwrap_err(),
            NameMismatch("work".into())
        );
        assert!(a.approve("work").is_ok());
    }

    #[test]
    fn syncing_onto_a_root_requires_typed_name() {
        let a = Action::Sync {
            from: Location::remote("a"),
            to: Location::remote("b"),
            options: Options::default(),
            both_ways: None,
            preview: Box::default(),
        };
        assert!(a.clone().approve("").is_err());
        assert!(a.approve("b").is_ok());
        // Both ways, either side can lose files.
        let two_way = |from: Location, to: Location| Action::Sync {
            from,
            to,
            options: Options::default(),
            both_ways: Some(Prefer::Newer),
            preview: Box::default(),
        };
        let (root, folder) = (Location::remote("a"), Location::remote("b").join("x"));
        for a in [
            two_way(root.clone(), folder.clone()),
            two_way(folder.clone(), root),
        ] {
            assert!(a.clone().approve("").is_err());
            assert!(a.approve("a").is_ok());
        }
        assert!(two_way(folder.clone(), folder).approve("").is_ok());
    }
}
