use std::collections::HashMap;

use crate::CONTEXT;

pub struct Symbols {
    map: HashMap<String, SymbolId>,
    list: Vec<String>,
}

impl Default for Symbols {
    fn default() -> Self {
        let mut _self = Self {
            map: HashMap::new(),
            list: Vec::new(),
        };
        for s in Self::BUILTIN {
            _self.add(s);
        }
        _self
    }
}

impl Symbols {
    pub const BUILTIN: &[&str] = &[
        "%start",
        "%main",
        "int",
        "bool",
        "char",
        "string",
        "list",
        "map",
        "print",
        "len",
        "contains",
        "push",
        "remove_at",
        "PROJECT_DIR",
    ];

    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, symbol: &str) -> SymbolId {
        let id = SymbolId(self.map.len());
        let overwritten = self.map.insert(symbol.to_string(), id).is_some();
        debug_assert!(!overwritten);
        self.list.push(symbol.to_string());
        id
    }

    pub fn get_or_add(&mut self, symbol: &str) -> SymbolId {
        if let Some(id) = self.map.get(symbol) {
            return *id;
        }
        self.add(symbol)
    }

    pub fn get(&self, symbol: &str) -> Option<SymbolId> {
        self.map.get(symbol).copied()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Returns an iterator over symbol IDs and associated strings.
    /// The returned symbol IDs are always `0..`
    pub fn iter(&self) -> impl Iterator<Item = (SymbolId, &str)> {
        (0..)
            .map(SymbolId)
            .zip(self.list.iter().map(String::as_str))
    }
}

impl std::ops::Index<SymbolId> for Symbols {
    type Output = str;

    fn index(&self, index: SymbolId) -> &Self::Output {
        &self.list[index.get()]
    }
}

utils::usize_newtype! {
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub SymbolId
}

impl SymbolId {
    // These must be synchronized with Symbols::BUILTIN.

    /// ID of the compiler-internal `%start` function.
    pub const START: Self = Self(0);
    /// ID of the compiler-internal `%main` function.
    pub const MAIN: Self = Self(1);
    pub const INT: Self = Self(2);
    pub const BOOL: Self = Self(3);
    pub const CHAR: Self = Self(4);
    pub const STRING: Self = Self(5);
    pub const LIST: Self = Self(6);
    pub const MAP: Self = Self(7);
    pub const PRINT: Self = Self(8);
    pub const LEN: Self = Self(9);
    pub const CONTAINS: Self = Self(10);
    pub const PUSH: Self = Self(11);
    pub const REMOVE_AT: Self = Self(12);
    pub const PROJECT_DIR: Self = Self(13);

    /// Applies `f` to the string this symbol ID represents.
    ///
    /// Requires an active context.
    /// Use [Context::with](crate::Context::with) to activate one.
    #[track_caller]
    pub fn with<Ret>(&self, f: impl FnOnce(&str) -> Ret) -> Ret {
        debug_assert!(
            CONTEXT.is_set(),
            "SymbolId::with used without an active context"
        );
        CONTEXT.with(|context| {
            let str = &context.symbols.list[self.get()];
            f(str)
        })
    }

    #[track_caller]
    pub fn to_string(&self) -> String {
        debug_assert!(
            CONTEXT.is_set(),
            "SymbolId::to_string used without an active context"
        );
        self.with(str::to_string)
    }

    #[track_caller]
    pub fn with_iter<Ret, I>(iter: I, f: impl FnOnce(SymbolStrIter<'_, I>) -> Ret) -> Ret
    where
        I: Iterator<Item = Self>,
    {
        debug_assert!(
            CONTEXT.is_set(),
            "SymbolId::with used without an active context"
        );
        CONTEXT.with(|context| {
            let list = &context.symbols.list;
            f(SymbolStrIter { list, iter })
        })
    }
}

impl std::fmt::Debug for SymbolId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with(|str| write!(f, "{str:?}"))
    }
}

impl std::fmt::Display for SymbolId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with(|str| f.write_str(str))
    }
}

#[derive(Clone, Copy)]
pub struct SymbolStrIter<'list, I> {
    list: &'list [String],
    iter: I,
}

impl<'list, I> Iterator for SymbolStrIter<'list, I>
where
    I: Iterator<Item = SymbolId>,
{
    type Item = &'list str;

    fn next(&mut self) -> Option<Self::Item> {
        self.iter.next().map(|id| self.list[id.get()].as_str())
    }
}
