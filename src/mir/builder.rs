use super::*;

pub struct FuncBuilder {
    /// Function name.
    name: String,
    /// Counter for the number of locals in this function.
    num_locals: usize,
    /// Total number of blocks, including partial ones.
    num_blocks: usize,
    current_block: (BlockId, Vec<Stmt>),
    queued_blocks: HashMap<BlockId, Vec<Stmt>>,
    finished_blocks: Vec<(BlockId, Block)>,
}

impl FuncBuilder {
    pub fn new(name: SymbolId, num_declared_locals: usize) -> Self {
        Self {
            name: name.to_string(),
            num_locals: 1 + num_declared_locals, // The return value and VarDecl locals exists at the start.
            num_blocks: 1,                       // Only the current block exists at the start.
            current_block: (BlockId(0), Vec::new()),
            queued_blocks: HashMap::new(),
            finished_blocks: Vec::new(),
        }
    }

    /// Creates a local for a statement without requiring a body.
    pub fn create_local(&mut self) -> LocalId {
        let id = LocalId(self.num_locals);
        self.num_locals += 1;
        id
    }

    #[must_use]
    pub fn push_op(&mut self, op: Op, target: Target) -> LocalId {
        debug_assert_ne!(self.current_block.0, BlockId::FINISHED);
        let local_id = match target {
            New => self.create_local(),
            To(var_id) => var_to_local(var_id),
        };
        self.current_block.1.push(Stmt { local_id, op });
        local_id
    }

    #[must_use]
    pub fn push_constant(&mut self, value: Constant, target: Target) -> LocalId {
        self.push_op(Op::Constant(value), target)
    }

    #[must_use]
    pub fn push_string(&mut self, text: StringSegment, target: Target) -> LocalId {
        self.push_op(
            Op::Constant(text.with_chars(|chars| Constant::List {
                elements: chars.map(Constant::Char).collect(),
                is_string: true,
            })),
            target,
        )
    }

    pub fn push_drop(&mut self, local_id: LocalId) {
        let ref_local_id = self.push_op(Op::PointToLocal(local_id), New);
        let _ = self.push_op(Op::Drop(ref_local_id), New);
    }

    pub fn push_drops(&mut self, local_ids: &[LocalId]) {
        for local_id in local_ids.iter().rev() {
            self.push_drop(*local_id);
        }
    }

    /// Creates a new block and returns its ID, but does not enter it.
    pub fn create_block(&mut self) -> BlockId {
        let id = BlockId(self.num_blocks);
        debug_assert!(id != BlockId::FINISHED);
        self.num_blocks += 1;
        self.queued_blocks.insert(id, Vec::new());
        id
    }

    /// Pushes an unconditional jump to `block_id` and also moves to it.
    pub fn jump_to(&mut self, block_id: BlockId) {
        debug_assert_ne!(self.current_block.0, block_id);
        self.push_jump(block_id, block_id);
    }

    /// Moves the cursor to `move_to_block_id` after pushing a jump to `target_block_id`.
    /// Does not push the jump (but still moves the cursor) if the current block is finished.
    pub fn push_jump(&mut self, target_block_id: BlockId, move_to_block_id: BlockId) {
        debug_assert_ne!(self.current_block.0, move_to_block_id);
        let (id, stmts) = std::mem::replace(
            &mut self.current_block,
            self.queued_blocks.remove_entry(&move_to_block_id).unwrap(),
        );
        if id != BlockId::FINISHED {
            let block = Block {
                stmts,
                branch: Branch::Jump(target_block_id),
            };
            self.finished_blocks.push((id, block));
        }
    }

    /// Moves the cursor to `true_id` after pushing a conditional jump to either `true_id` or `false_id`.
    /// Does not push the jump (but still moves the cursor) if the current block is finished.
    pub fn cond_jump_to(&mut self, cond: LocalId, true_id: BlockId, false_id: BlockId) {
        // Negates the condition because that tends to keep the MIR stmt ordering the same as in HIR.
        // NOTE: The Not needs to be pushed before replacing the current block.
        let not_cond = if self.current_block.0 != BlockId::FINISHED {
            self.push_op(Op::Not(cond), New)
        } else {
            LocalId(usize::MAX) // Not actually used, but satisfies the compiler.
        };
        let (id, stmts) = std::mem::replace(
            &mut self.current_block,
            self.queued_blocks.remove_entry(&true_id).unwrap(),
        );
        if id != BlockId::FINISHED {
            let block = Block {
                stmts,
                branch: Branch::Cond {
                    cond: not_cond,
                    true_target: false_id, // false_id because the condition is negated
                    false_target: true_id,
                },
            };
            self.finished_blocks.push((id, block));
        }
    }

    /// Finishes the current block and then moves the builder into the FINISHED state.
    /// This means that further writes should not be performed without moving
    /// the cursor to a different block first.
    /// If there current block is already finished, then this does nothing.
    pub fn finish_block(&mut self, branch: Branch) {
        if self.current_block.0 != BlockId::FINISHED {
            let (id, stmts) =
                std::mem::replace(&mut self.current_block, (BlockId::FINISHED, Vec::new()));
            let block = Block { stmts, branch };
            self.finished_blocks.push((id, block));
        }
    }

    pub fn build(mut self) -> Func {
        debug_assert!(self.current_block.1.is_empty());
        debug_assert!(!self.queued_blocks.contains_key(&BlockId::FINISHED));
        debug_assert!(self.queued_blocks.is_empty());

        // Replace placeholder block IDs with new ones now that their final positions are known.
        {
            let mut id_map = Vec::from_iter(std::iter::repeat_n(
                BlockId(usize::MAX),
                self.finished_blocks.len(),
            ));
            for (new_id, (old_id, _)) in self.finished_blocks.iter().enumerate() {
                debug_assert_ne!(*old_id, BlockId::FINISHED);
                id_map[old_id.get()] = BlockId(new_id);
            }
            for (_, block) in &mut self.finished_blocks {
                match &mut block.branch {
                    Branch::Jump(target) => *target = id_map[target.get()],
                    Branch::Cond {
                        cond: _,
                        true_target,
                        false_target,
                    } => {
                        *true_target = id_map[true_target.get()];
                        *false_target = id_map[false_target.get()];
                    }
                    Branch::Return => {}
                }
            }
        }
        Func {
            name: self.name,
            stack_space: self.num_locals,
            blocks: self
                .finished_blocks
                .into_iter()
                .map(|(_, block)| block)
                .collect(),
        }
    }
}
