#[macro_export]
macro_rules! usize_newtype {
    { #[$attrs:meta] $vis:vis $name:ident with Display } => {
        ::macros::usize_newtype!(#[$attrs] $vis $name);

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
