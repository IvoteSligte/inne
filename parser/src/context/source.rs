use super::CONTEXT;

#[derive(Clone)]
pub struct Sources(Vec<Source>);

impl Sources {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn add(&mut self, source: Source) -> SourceId {
        let len = self.0.len();
        self.0.push(source);
        SourceId(len)
    }

    pub fn find(&self, source_path: &str) -> Option<SourceId> {
        self.0
            .iter()
            .position(|source| source.path == source_path)
            .map(|index| SourceId(index))
    }

    pub fn contains(&self, source_path: &str) -> bool {
        self.find(source_path).is_some()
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
    /// File-system path to the file.
    pub path: String,
    pub text: String,
}

macros::usize_newtype! {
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
