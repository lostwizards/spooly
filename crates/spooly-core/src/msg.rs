//! User-visible text produced by the core (undo labels, notifications, errors): an English
//! template with "{}" placeholders plus its arguments, translated by the UI.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    pub key: &'static str,
    pub args: Vec<String>,
}

impl Msg {
    pub fn new(key: &'static str) -> Self {
        Msg { key, args: vec![] }
    }

    pub fn with(key: &'static str, args: impl IntoIterator<Item = String>) -> Self {
        Msg { key, args: args.into_iter().collect() }
    }

    /// The English text, placeholders filled in.
    pub fn english(&self) -> String {
        fill(self.key, &self.args)
    }
}

/// Replaces each "{}" of `template` with the next argument.
pub fn fill(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    let mut i = 0;
    while let Some(pos) = rest.find("{}") {
        out.push_str(&rest[..pos]);
        if let Some(a) = args.get(i) {
            out.push_str(a);
        }
        i += 1;
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    out
}

#[macro_export]
macro_rules! msg {
    ($key:literal) => { $crate::msg::Msg::new($key) };
    ($key:literal, $($arg:expr),+ $(,)?) => { $crate::msg::Msg::with($key, [$(($arg).to_string()),+]) };
}
