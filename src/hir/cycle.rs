use super::*;

pub fn add_cycle_errors(
    errors: &mut Errors,
    funcs: &[Func],
    globals: &[Global],
    cycles: Vec<Cycle>,
) {
    for (start_global_id, other_def_ids_in_cycle) in cycles {
        let start_global = &globals[start_global_id.get()];
        let mut contexts = Vec::with_capacity(other_def_ids_in_cycle.len() + 1);
        for (i, other_def_id) in other_def_ids_in_cycle.into_iter().enumerate() {
            let (kind, name) = match other_def_id {
                DefId::Global(global_id) => ("global", globals[global_id.get()].name),
                DefId::Func(func_id) => ("function", funcs[func_id.get()].name),
            };
            let message = match i == 0 {
                true => format!("It depends on {kind} '{}' defined here", name.0),
                false => format!("Which in turn depends on {kind} '{}' defined here", name.0),
            };
            contexts.push((message, name.1));
        }
        contexts.push((
            format!(
                "Which then depends on global '{}', completing the cycle",
                start_global.name.0
            ),
            start_global.name.1,
        ));
        errors.add_with_contexts(
            format!(
                "The global '{}' depends on itself, forming a cycle",
                start_global.name.0
            ),
            start_global.name.1,
            contexts,
        );
    }
}

pub struct CycleChecker {
    pub current_def_id: Option<DefId>,
    pub dependency_map: HashMap<DefId, HashSet<DefId>>,
}

impl CycleChecker {
    pub fn new() -> Self {
        Self {
            current_def_id: None,
            dependency_map: HashMap::new(),
        }
    }

    pub fn add_def(&mut self, def_id: DefId) {
        debug_assert!(!def_id.is_builtin());
        let exists = self
            .dependency_map
            .insert(def_id, Default::default())
            .is_some();
        debug_assert!(!exists);
    }

    pub fn set_current_def(&mut self, def_id: DefId) {
        debug_assert!(self.current_def_id.is_none());
        debug_assert!(!def_id.is_builtin());
        self.current_def_id = Some(def_id);
        self.dependency_map.entry(def_id).or_default();
    }

    pub fn clear_current_def(&mut self) {
        self.current_def_id = None;
    }

    pub fn link_to(&mut self, other: DefId) {
        if other.is_builtin() {
            // Builtins can never form cycles.
            return;
        }
        if let Some(current) = self.current_def_id {
            self.dependency_map
                .entry(current)
                .or_default()
                .insert(other);
        }
    }

    /// Returns a list of [GlobalId]s that can be ordered unambiguously with dependents before dependencies,
    /// and a list of detected cycles, which may not cover all cycles, but if the list is empty,
    /// then the ordering is guaranteed to be unambiguous.
    pub fn into_canonical_ordering(
        mut self,
        funcs: &[Func],
        globals: &[Global],
    ) -> (Vec<GlobalId>, Vec<Cycle>) {
        let mut ordering = Vec::with_capacity(self.dependency_map.len());
        // "Sources", for a graph, means no incoming edges.
        let mut new_sources = Vec::new();
        let mut old_sources = Vec::new();

        while !self.dependency_map.is_empty() {
            new_sources.extend(
                self.dependency_map
                    .extract_if(|_, dependents| {
                        for source in old_sources.iter().copied() {
                            dependents.remove(&source);
                        }
                        dependents.is_empty()
                    })
                    .map(|(def_id, _)| def_id),
            );
            // Sort so that order is preserved when items were correctly ordered in the source.
            // This is more intuitive as the user expects globals to be evaluated in the order they are defined.
            //
            // It also ensures that globals in compiled dependencies are never reordered,
            // since those are always sources.
            new_sources.sort_unstable();

            if !new_sources.is_empty() {
                ordering.extend(new_sources.iter().copied().filter_map(DefId::into_global));

                // Equal to `old_sources = new_sources`, but without deallocating old_sources
                old_sources.clear();
                std::mem::swap(&mut new_sources, &mut old_sources);
                continue;
            }
            // Use the first global so that the reported cycle is deterministic.
            let Some(start_global_id) = self
                .dependency_map
                .keys()
                .copied()
                .filter_map(DefId::into_global)
                .min_by_key(|global_id| globals[global_id.get()].name.1)
            else {
                // No more globals, and cycles between functions are allowed, so the ordering is finished.
                break;
            };
            let start_def_id = DefId::Global(start_global_id);
            let mut dependencies = self.dependency_map.get_mut(&start_def_id).unwrap();
            // There are no nodes in dependent_map that are not part of a cycle,
            // but there may be multiple (possibly independent) cycles.
            let mut cycle = Vec::new();
            loop {
                // This only takes one of the dependents because it makes the cycles
                // visualization easier to understand for the end user.
                //
                // The min value is used for determinism.
                let def_id = *dependencies
                    .iter()
                    .min_by_key(|def_id| match def_id {
                        DefId::Global(global_id) => globals[global_id.get()].name.1,
                        DefId::Func(func_id) => funcs[func_id.get()].name.1,
                    })
                    .unwrap();
                // Remove def_id to prevent an infinite loop if the same node is visited
                // twice due to multiple interconnected cycles.
                dependencies.remove(&def_id);

                if def_id == start_def_id {
                    break;
                }
                if let Some(index) = cycle
                    .iter()
                    .position(|cycle_def_id| *cycle_def_id == def_id)
                {
                    // Shorten the path if a detour into a second connected cycle is taken.
                    cycle.truncate(index);
                    dependencies = self.dependency_map.get_mut(&def_id).unwrap();
                    continue;
                }
                cycle.push(def_id);
                dependencies = self.dependency_map.get_mut(&def_id).unwrap();
            }
            // Currently only extracting one cycle because the algorithm involves modifying
            // self.dependent_map, which may break interconnected cycles.
            return (ordering, vec![(start_global_id, cycle)]);
        }
        (ordering, Vec::new())
    }
}

type Cycle = (GlobalId, Vec<DefId>);

#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Hash)]
pub enum DefId {
    Global(GlobalId),
    Func(FuncId),
}

impl DefId {
    pub const fn into_global(self) -> Option<GlobalId> {
        match self {
            DefId::Global(global_id) => Some(global_id),
            DefId::Func(_) => None,
        }
    }

    pub const fn is_builtin(&self) -> bool {
        match self {
            DefId::Global(_) => false,
            DefId::Func(func_id) => func_id.is_builtin(),
        }
    }
}
