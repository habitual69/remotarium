use rt_rc::types::{Example, Provider, ProviderOption};
use std::collections::BTreeMap;

/// Only what the person entered. Anything missing uses rclone's default.
pub type Values = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Text,
    /// Stored obscured, never shown.
    Password,
    /// Shown masked, but sent as typed.
    Secret,
    Toggle,
    Number,
    Duration,
    Size,
    /// `true`, `false` or `unset`.
    Tristate,
    /// A remote or a folder.
    Place,
    /// Several of them, each with a name or a way to use it.
    Places {
        named: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub option: ProviderOption,
    pub kind: FieldKind,
    /// First line of the help text.
    pub summary: String,
    /// The rest of the help text, if any.
    pub details: String,
}

impl Field {
    /// Choices that apply, given the other values.
    pub fn choices(&self, values: &Values) -> Vec<&Example> {
        let provider = provider(values);
        let all = self.option.examples.iter();
        all.filter(|e| matches(provider, &e.provider)).collect()
    }
    /// Whether only the listed choices are allowed.
    pub fn exclusive(&self) -> bool {
        self.option.exclusive
    }
    pub fn label(&self) -> String {
        let mut words = self.option.name.replace('_', " ");
        if let Some(first) = words.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        for (plain, proper) in [
            (" id", " ID"),
            (" url", " URL"),
            (" ssl", " SSL"),
            (" api", " API"),
        ] {
            if words.ends_with(plain) {
                words = words.replace(plain, proper);
            }
        }
        words
    }
    /// The value in effect: what was entered, or rclone's default.
    pub fn value<'a>(&'a self, values: &'a Values) -> &'a str {
        values
            .get(&self.option.name)
            .map_or(&self.option.default_str, String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct Form {
    pub fields: Vec<Field>,
}

impl Form {
    pub fn from_provider(p: &Provider) -> Self {
        // 2 is rclone's flag for "not in the configurator".
        let shown = p.options.iter().filter(|o| o.hide & 2 == 0);
        Self {
            fields: shown.map(|o| field_of(&p.name, o)).collect(),
        }
    }

    /// Fields that apply to the chosen provider, in rclone's order.
    pub fn visible_fields<'a>(
        &'a self,
        values: &'a Values,
        advanced: bool,
    ) -> impl Iterator<Item = &'a Field> {
        let provider = provider(values);
        self.fields
            .iter()
            .filter(move |f| f.option.advanced == advanced && matches(provider, &f.option.provider))
    }

    /// Values to send: only those that apply, without blanks.
    pub fn submit(&self, values: &Values) -> Values {
        [false, true]
            .into_iter()
            .flat_map(|a| self.visible_fields(values, a))
            .filter_map(|f| values.get_key_value(&f.option.name))
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

fn field_of(provider: &str, o: &ProviderOption) -> Field {
    let mut field = question(o.clone());
    // Those that are built on other remotes all call it one of these.
    match o.name.as_str() {
        "remote" => field.kind = FieldKind::Place,
        "upstreams" => {
            let named = provider == "combine";
            field.kind = FieldKind::Places { named };
            // rclone explains how to write them in one line, which nobody has to do here.
            field.summary = match named {
                true => "Each of them becomes a folder in the new remote.",
                false => "Their contents are shown together, as one.",
            }
            .into();
            field.details.clear();
        }
        _ => {}
    }
    field
}

/// A single option as a field. Also used for rclone's follow-up questions.
pub fn question(option: ProviderOption) -> Field {
    let kind = match option.kind.as_str() {
        _ if option.is_password => FieldKind::Password,
        "bool" => FieldKind::Toggle,
        "int" => FieldKind::Number,
        "Duration" => FieldKind::Duration,
        "SizeSuffix" => FieldKind::Size,
        "Tristate" => FieldKind::Tristate,
        _ if option.sensitive && is_secret(&option.name) => FieldKind::Secret,
        _ => FieldKind::Text,
    };
    let help = option.help.trim();
    let (summary, details) = help.split_once('\n').unwrap_or((help, ""));
    Field {
        summary: summary.trim().to_owned(),
        details: details.trim().to_owned(),
        kind,
        option,
    }
}

fn is_secret(name: &str) -> bool {
    ["secret", "token", "key", "pass", "credential"]
        .iter()
        .any(|w| name.contains(w))
}

fn provider(values: &Values) -> &str {
    values.get("provider").map_or("", String::as_str)
}

/// Same rule as rclone: a list of names, or `!` and a list of names to leave out.
fn matches(chosen: &str, rule: &str) -> bool {
    if chosen.is_empty() || rule.is_empty() {
        return true;
    }
    let (negate, list) = match rule.strip_prefix('!') {
        Some(list) => (true, list),
        None => (false, rule),
    };
    list.split(',').any(|p| p == chosen) != negate
}
