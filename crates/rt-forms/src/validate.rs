use crate::{
    Field, FieldKind, Form, Values,
    places::{parts_problem, place_problem},
};

impl Form {
    /// Problems by option name, in the order the fields are shown.
    pub fn validate(&self, values: &Values) -> Vec<(String, String)> {
        [false, true]
            .into_iter()
            .flat_map(|a| self.visible_fields(values, a))
            .filter_map(|f| Some((f.option.name.clone(), f.problem(values)?)))
            .collect()
    }
}

impl Field {
    pub fn problem(&self, values: &Values) -> Option<String> {
        let v = self.value(values).trim();
        if v.is_empty() {
            return self
                .option
                .required
                .then(|| format!("Enter {}", article(&self.label())));
        }
        match self.kind {
            FieldKind::Place => return place_problem(v),
            FieldKind::Places { named } => return parts_problem(v, named),
            _ => {}
        }
        let ok = match self.kind {
            FieldKind::Number => v.parse::<i64>().is_ok(),
            FieldKind::Duration => is_duration(v),
            FieldKind::Size => is_size(v),
            _ => true,
        };
        if ok {
            return None;
        }
        Some(match self.kind {
            FieldKind::Number => "Enter a whole number".into(),
            FieldKind::Duration => "Enter a time such as 30s, 5m or 1h30m".into(),
            _ => "Enter a size such as 64M or 1G".into(),
        })
    }
}

fn article(label: &str) -> String {
    format!("the {}", label.to_lowercase())
}

fn is_size(v: &str) -> bool {
    if v == "off" {
        return true;
    }
    let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = v[digits.len()..].to_ascii_lowercase();
    let known = ["", "b", "k", "m", "g", "t", "p", "e"];
    let base = ["ib", "i"].iter().find_map(|end| unit.strip_suffix(end));
    digits.parse::<f64>().is_ok_and(|n| n >= 0.0) && known.contains(&base.unwrap_or(&unit))
}

fn is_duration(v: &str) -> bool {
    if v == "off" || v.parse::<f64>().is_ok() {
        return true;
    }
    let mut rest = v.strip_prefix('-').unwrap_or(v);
    while !rest.is_empty() {
        let n = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        if n.len() == rest.len() {
            return false;
        }
        let units = ["ms", "us", "µs", "ns", "h", "m", "s", "d", "w", "M", "y"];
        let Some(next) = units.iter().find_map(|u| n.strip_prefix(u)) else {
            return false;
        };
        rest = next;
    }
    true
}
