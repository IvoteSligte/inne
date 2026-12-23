#[macro_export]
macro_rules! usize_newtype {
    { #[$attrs:meta] $vis:vis $name:ident with Display } => {
        ::utils::usize_newtype!(#[$attrs] $vis $name);

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }
    };
    { #[$attrs:meta] $vis:vis $name:ident } => {
        #[$attrs]
        pub struct $name(pub usize);

        impl $name {
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}

pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

pub fn is_project_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn write_comma_separated(
    f: &mut std::fmt::Formatter<'_>,
    items: impl IntoIterator<Item = impl std::fmt::Display>,
) -> Result<(), std::fmt::Error> {
    Ok(for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            f.write_str(", ")?;
        }
        item.fmt(f)?;
    })
}

pub fn write_function_call(
    f: &mut std::fmt::Formatter<'_>,
    name: &str,
    args: impl IntoIterator<Item = impl std::fmt::Display>,
) -> Result<(), std::fmt::Error> {
    write!(f, "{name}(")?;
    write_comma_separated(f, args)?;
    f.write_str(")")
}
