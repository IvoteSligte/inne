use std::path::PathBuf;

use super::CONTEXT;

#[derive(Clone)]
pub struct Sources(Vec<Source>);

impl Sources {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn add(&mut self, source: Source) -> SourceId {
        debug_assert!(
            !self
                .0
                .iter()
                .any(|existing_source| existing_source.module_path == source.module_path),
            "Duplicate source path: '{}'",
            source.module_path
        );
        let len = self.0.len();
        self.0.push(source);
        SourceId(len)
    }

    /// Returns the first source with the given path if there are multiple.
    pub fn find(&self, module_path: &ModulePath) -> Option<SourceId> {
        self.0
            .iter()
            .position(|source| source.module_path == *module_path)
            .map(SourceId)
    }

    pub fn find_full_path(&self, full_path: &str) -> Option<SourceId> {
        self.0
            .iter()
            .position(|source| source.full_path == *full_path)
            .map(SourceId)
    }

    pub fn contains(&self, module_path: &ModulePath) -> bool {
        self.find(module_path).is_some()
    }

    pub fn get(&self, id: SourceId) -> Option<&Source> {
        self.0.get(id.get())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (SourceId, &Source)> {
        (0..).map(SourceId).zip(self.0.iter())
    }
}

impl std::ops::Index<SourceId> for Sources {
    type Output = Source;

    fn index(&self, index: SourceId) -> &Self::Output {
        &self.0[index.get()]
    }
}

#[derive(Clone)]
pub struct Source {
    /// Path to the file as shown in error messages.
    pub full_path: PathBuf,
    pub module_path: ModulePath,
    pub text: String,
}

impl Source {
    /// Converts the full path to a string so it can be printed.
    /// Uses `PathBuf::display` and has the same platform-specific lossy conversion disadvantage.
    pub fn full_path_string(&self) -> String {
        self.full_path.display().to_string()
    }
}

utils::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub SourceId
}

impl SourceId {
    /// Compiler-internal value that can be used when as default source ID.
    pub const DEFAULT: Self = Self(usize::MAX);

    /// Requires an active context.
    /// Use [Context::with](crate::Context::with) to activate one.
    #[track_caller]
    pub fn with<Ret>(&self, f: impl FnOnce(&Source) -> Ret) -> Ret {
        debug_assert_ne!(*self, Self::DEFAULT);
        debug_assert!(
            CONTEXT.is_set(),
            "SourceId::get used without an active context"
        );
        CONTEXT.with(|context| {
            let source = context.sources.get(*self).unwrap();
            f(source)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModulePath {
    project_name: String,
    /// Path relative to the project root. Parts are Inne names separated by `/`.
    /// May not have an extension or start with `./`
    /// Examples: `module`, `module/submodule`, `main`
    relative_path: String,
}

impl ModulePath {
    pub fn new(project_name: impl ToString, relative_path: impl ToString) -> Self {
        let project_name = project_name.to_string();
        let relative_path = relative_path
            .to_string()
            .split(std::path::is_separator)
            .fold(String::new(), |acc, segment| match acc.as_str() {
                "" => String::from(segment),
                _ => acc + "/" + segment,
            });

        debug_assert!(utils::is_project_name(&project_name));
        debug_assert!(
            std::path::Path::new(&relative_path).extension().is_none(),
            "Relative module path '{relative_path}' may not have an extension"
        );
        debug_assert!(
            relative_path.split('/').all(utils::is_name),
            "Invalid relative module path: '{relative_path}'"
        );
        debug_assert!(relative_path.starts_with(|c: char| c.is_ascii_alphabetic()));
        debug_assert!(relative_path.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_'));
        Self {
            project_name,
            relative_path,
        }
    }

    pub fn project_name(&self) -> &str {
        &self.project_name
    }

    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }

    /// Returns `(project_name, relative_path)`
    pub fn into_parts(self) -> (String, String) {
        (self.project_name, self.relative_path)
    }

    /// True if this module is the main module of its respective project.
    /// Note that this does not mean that it is also the main module of the *current* project.
    pub fn is_main(&self) -> bool {
        self.relative_path == "main"
    }

    pub fn starts_with_segments<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> bool {
        let mut iter = self.iter();
        // Avoiding Iterator::zip because it returns None after the *shortest* of both iterators is exhausted.
        segments
            .into_iter()
            .all(|segment| iter.next() == Some(segment))
    }

    /// Iterates over the path's segments.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &str> + Clone {
        std::iter::once(self.project_name.as_str()).chain(self.iter_relative())
    }

    pub fn iter_relative(&self) -> impl DoubleEndedIterator<Item = &str> + Clone {
        self.relative_path.split('/')
    }
}

impl std::fmt::Display for ModulePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.project_name, self.relative_path)
    }
}
