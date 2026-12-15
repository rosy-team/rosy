//! # Type Resolution
//!
//! Dependency-graph-based type inference pass that runs between AST
//! construction and transpilation. Fills in `Option<RosyType>` fields
//! left as `None` during parsing.
//!
//! ## Algorithm
//!s
//! 1. Walk the AST to discover all "type slots" (variables, function args,
//!    function return types, procedure args)
//! 2. Build a dependency graph between unresolved slots
//! 3. Topologically sort (Kahn's algorithm) and resolve from leaves inward
//! 4. Report cycles as errors

use crate::compiler::name_map::NameMap;
use crate::errors::RosyError;
use crate::program::Program;
use crate::program::expressions::*;
use crate::program::statements::*;
use crate::syntax_config;
use crate::transpile::{TranspileableExpr, TranspileableStatement};
use anyhow::{Result, anyhow};
use rosy_lib::RosyType;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

// ─── Type Slot ──────────────────────────────────────────────────────────────

/// A unique identifier for a type slot in the dependency graph.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TypeSlot {
    /// A variable declaration: (scope_path, variable_name)
    Variable(Vec<String>, String),
    /// A function return type: (scope_path, function_name)
    FunctionReturn(Vec<String>, String),
    /// A function/procedure argument: (scope_path, callable_name, arg_name)
    Argument(Vec<String>, String, String),
}
impl std::fmt::Display for TypeSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TypeSlot::Variable(scope, name) => {
                if scope.is_empty() {
                    write!(f, "variable '{}'", name)
                } else {
                    write!(f, "variable '{}' (in {})", name, scope.join(" > "))
                }
            }
            TypeSlot::FunctionReturn(scope, name) => {
                if scope.is_empty() {
                    write!(f, "return type of function '{}'", name)
                } else {
                    write!(
                        f,
                        "return type of function '{}' (in {})",
                        name,
                        scope.join(" > ")
                    )
                }
            }
            TypeSlot::Argument(scope, callable, arg) => {
                if scope.is_empty() {
                    write!(f, "argument '{}' of '{}'", arg, callable)
                } else {
                    write!(
                        f,
                        "argument '{}' of '{}' (in {})",
                        arg,
                        callable,
                        scope.join(" > ")
                    )
                }
            }
        }
    }
}

// ─── Resolution Rule ────────────────────────────────────────────────────────

/// Describes *how* to compute a slot's type once all its dependencies are resolved.
#[derive(Debug, Clone)]
pub enum ResolutionRule {
    /// The type is already known from an explicit annotation.
    Explicit(RosyType),
    /// Inferred from an assignment RHS or call-site argument expression.
    InferredFrom {
        recipe: ExprRecipe,
        /// Human-readable explanation of where this inference came from.
        reason: String,
    },
    /// Mirrors another slot exactly (e.g., return type from implicit return var).
    Mirror {
        source: TypeSlot,
        /// Human-readable explanation of why this slot mirrors another.
        reason: String,
    },
    /// No rule has been established yet — the slot is truly unknown.
    /// Will remain unresolved and trigger an error if not replaced.
    Unresolved,
}

// ─── Expression Recipe ──────────────────────────────────────────────────────

/// A lightweight "recipe" for computing the type of an expression.
/// Stores just enough info to re-derive the type once dependencies are resolved.
#[derive(Debug, Clone)]
pub enum ExprRecipe {
    /// A literal type — always known.
    Literal(RosyType),
    /// A variable reference — look up its slot.
    Variable(TypeSlot),
    /// An indexed variable reference — look up its slot and reduce dimensions.
    /// e.g., `A(R)(C)` on a 2D array has num_indices=2, reducing RE** to RE.
    IndexedVariable(TypeSlot, usize),
    /// A binary operator applied to two sub-recipes.
    BinaryOp {
        op: rosy_lib::BinaryOp,
        left: Box<ExprRecipe>,
        right: Box<ExprRecipe>,
    },
    /// A binary concat of two sub-recipes.
    Concat(Box<ExprRecipe>, Box<ExprRecipe>),
    /// Named unary intrinsic — result comes from `rosy_lib::unary_return_type`.
    UnaryIntrinsic {
        name: String,
        inner: Box<ExprRecipe>,
    },
    /// Wraps a recipe and adds dimensions to the result type.
    /// Used when inferring a variable's type from an indexed assignment:
    /// e.g., `X[0, 1] := 2` means the RHS is RE, but X should be (RE 2D).
    WithDimensions(Box<ExprRecipe>, usize),
    /// Expression whose type couldn't be determined statically.
    /// The optional string provides context (e.g. undeclared variable name).
    Unknown(Option<String>),
}

impl std::fmt::Display for ExprRecipe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExprRecipe::Literal(t) => write!(f, "{t}"),
            ExprRecipe::Variable(s) => write!(f, "{s}"),
            ExprRecipe::IndexedVariable(s, n) => write!(f, "{s}[{n} index]"),
            ExprRecipe::BinaryOp { op, left, right } => write!(f, "({left} {op:?} {right})"),
            ExprRecipe::Concat(left, right) => write!(f, "({left} & {right})"),
            ExprRecipe::UnaryIntrinsic { name, inner } => write!(f, "{name}({inner})"),
            ExprRecipe::WithDimensions(inner, n) => write!(f, "{inner} +{n}D"),
            ExprRecipe::Unknown(None) => write!(f, "?"),
            ExprRecipe::Unknown(Some(ctx)) => write!(f, "? ({ctx})"),
        }
    }
}

impl ExprRecipe {
    /// Returns true if this recipe references the given type slot.
    pub fn references_slot(&self, target: &TypeSlot) -> bool {
        match self {
            ExprRecipe::Literal(_) | ExprRecipe::Unknown(_) => false,
            ExprRecipe::Variable(s) | ExprRecipe::IndexedVariable(s, _) => s == target,
            ExprRecipe::BinaryOp { left, right, .. } | ExprRecipe::Concat(left, right) => {
                left.references_slot(target) || right.references_slot(target)
            }
            ExprRecipe::UnaryIntrinsic { inner, .. } | ExprRecipe::WithDimensions(inner, _) => {
                inner.references_slot(target)
            }
        }
    }

    /// Derive / DA stays a cell. Concatenation builds a vector.
    fn open_kind(&self) -> OpenKind {
        match self {
            ExprRecipe::Literal(t) => match t.base_type {
                rosy_lib::RosyBaseType::DA | rosy_lib::RosyBaseType::CD => OpenKind::Da,
                rosy_lib::RosyBaseType::VE => OpenKind::Vec,
                _ => OpenKind::Plain,
            },
            ExprRecipe::Concat(left, right) => {
                left.open_kind().join(right.open_kind()).join(OpenKind::Vec)
            }
            // `V|(1&N)`: the `&` picks elements, it does not build the result.
            // A one-element range is a real in COSY, so the index's concat must
            // not mark the target as a vector.
            ExprRecipe::BinaryOp {
                op: rosy_lib::BinaryOp::Extract,
                left,
                ..
            } => left.open_kind(),
            ExprRecipe::BinaryOp { op, left, right } => {
                let inner = left.open_kind().join(right.open_kind());
                if *op == rosy_lib::BinaryOp::Derive {
                    inner.join(OpenKind::Da)
                } else {
                    inner
                }
            }
            // TYPE((0&0)) is a real type code. Don't inherit the inner concat.
            ExprRecipe::UnaryIntrinsic { name, .. } => {
                if name.eq_ignore_ascii_case("DA") || name.eq_ignore_ascii_case("CD") {
                    OpenKind::Da
                } else if name.eq_ignore_ascii_case("VE") {
                    OpenKind::Vec
                } else {
                    OpenKind::Plain
                }
            }
            ExprRecipe::WithDimensions(inner, _) => inner.open_kind(),
            ExprRecipe::Variable(_)
            | ExprRecipe::IndexedVariable(_, _)
            | ExprRecipe::Unknown(_) => OpenKind::Plain,
        }
    }

    /// Slots that flow out as a series. A constant term, a coefficient, a
    /// comparison, or `VMIN` stops the flow: the result is a real.
    fn collect_series_flow(&self, flow: &mut HashSet<TypeSlot>, indexed: &mut Vec<TypeSlot>) {
        match self {
            ExprRecipe::Literal(_) | ExprRecipe::Unknown(_) => {}
            ExprRecipe::Variable(slot) => {
                flow.insert(slot.clone());
            }
            ExprRecipe::IndexedVariable(slot, n) => {
                flow.insert(slot.clone());
                if *n > 0 {
                    indexed.push(slot.clone());
                }
            }
            ExprRecipe::Concat(left, right) => {
                left.collect_series_flow(flow, indexed);
                right.collect_series_flow(flow, indexed);
            }
            ExprRecipe::WithDimensions(inner, _) => inner.collect_series_flow(flow, indexed),
            ExprRecipe::BinaryOp { op, left, right } => {
                let stops = matches!(
                    op,
                    rosy_lib::BinaryOp::Eq
                        | rosy_lib::BinaryOp::Neq
                        | rosy_lib::BinaryOp::Lt
                        | rosy_lib::BinaryOp::Gt
                        | rosy_lib::BinaryOp::Lte
                        | rosy_lib::BinaryOp::Gte
                        | rosy_lib::BinaryOp::And
                        | rosy_lib::BinaryOp::Or
                        | rosy_lib::BinaryOp::Extract
                );
                if !stops {
                    left.collect_series_flow(flow, indexed);
                    right.collect_series_flow(flow, indexed);
                }
            }
            ExprRecipe::UnaryIntrinsic { name, inner } => {
                if !real_result_intrinsic(name) {
                    inner.collect_series_flow(flow, indexed);
                }
            }
        }
    }
}

/// `CONS` / `VMIN` / `LENGTH` / `ABS` return a real even when the argument is a series.
fn real_result_intrinsic(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "CONS", "TYPE", "LENGTH", "VMIN", "VMAX", "NINT", "INT", "NORM", "ABS",
    ];
    NAMES.iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// `CONS`, `INT` and `NINT` of an untyped cell keep a CM, CD or vector
/// kind (CONS of a CM or CD is a CM, INT/NINT of a vector a vector), so
/// their result is a real only when the cell cannot hold one of those.
pub fn kind_preserving_intrinsic(name: &str) -> bool {
    ["CONS", "INT", "NINT"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// Cells that can hold a CM or CD (`complex`) and cells that can hold a
/// vector (`vector`), see `TypeResolver::cells_with_wide_kinds`.
#[derive(Debug, Default, Clone)]
pub struct WideKinds {
    pub complex: HashSet<TypeSlot>,
    pub vector: HashSet<TypeSlot>,
}

impl WideKinds {
    /// `CONS` of these slots keeps a CM or CD; `INT` / `NINT` keep a vector
    /// (CONS of a vector is a real, COSY: its largest absolute value).
    pub fn kept_by(&self, name: &str, slots: &[TypeSlot]) -> bool {
        let set = if name.eq_ignore_ascii_case("CONS") {
            &self.complex
        } else if name.eq_ignore_ascii_case("INT") || name.eq_ignore_ascii_case("NINT") {
            &self.vector
        } else {
            return false;
        };
        slots.iter().any(|s| set.contains(s))
    }
}

/// Slots whose value an expression passes on (see `collect_series_flow`):
/// what `CONS(...)` of it reads.
pub fn value_slots(recipe: &ExprRecipe) -> Vec<TypeSlot> {
    let mut flow = HashSet::new();
    let mut indexed = Vec::new();
    recipe.collect_series_flow(&mut flow, &mut indexed);
    flow.into_iter().collect()
}

/// `slot` is an operand of `+ - * / ^` or of a numeric function somewhere
/// in `recipe`. A string there is a COSY type error.
fn arithmetic_use(recipe: &ExprRecipe, slot: &TypeSlot) -> bool {
    let is_slot = |r: &ExprRecipe| matches!(r, ExprRecipe::Variable(s) | ExprRecipe::IndexedVariable(s, _) if s == slot);
    match recipe {
        ExprRecipe::Literal(_)
        | ExprRecipe::Unknown(_)
        | ExprRecipe::Variable(_)
        | ExprRecipe::IndexedVariable(..) => false,
        ExprRecipe::BinaryOp { op, left, right } => {
            let arithmetic = matches!(
                op,
                rosy_lib::BinaryOp::Add
                    | rosy_lib::BinaryOp::Sub
                    | rosy_lib::BinaryOp::Mult
                    | rosy_lib::BinaryOp::Div
                    | rosy_lib::BinaryOp::Pow
            );
            (arithmetic && (is_slot(left) || is_slot(right)))
                || arithmetic_use(left, slot)
                || arithmetic_use(right, slot)
        }
        ExprRecipe::Concat(left, right) => {
            arithmetic_use(left, slot) || arithmetic_use(right, slot)
        }
        ExprRecipe::UnaryIntrinsic { name, inner } => {
            const NUMERIC: &[&str] = &[
                "SQRT", "SQR", "SIN", "COS", "TAN", "ASIN", "ACOS", "ATAN", "SINH", "COSH", "TANH",
                "EXP", "LOG", "INT", "NINT", "ABS",
            ];
            (NUMERIC.iter().any(|n| name.eq_ignore_ascii_case(n)) && is_slot(inner))
                || arithmetic_use(inner, slot)
        }
        ExprRecipe::WithDimensions(inner, _) => arithmetic_use(inner, slot),
    }
}

/// `M(I)` on a 0-d cell is a COSY array. A scalar DA cannot be indexed.
fn scalar_index_blocks_da(node: &GraphNode) -> bool {
    node.indexed && node.resolved.is_none_or(|ty| ty.dimensions == 0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenKind {
    Plain,
    Vec,
    Da,
}

impl OpenKind {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Da, _) | (_, Self::Da) => Self::Da,
            (Self::Vec, _) | (_, Self::Vec) => Self::Vec,
            _ => Self::Plain,
        }
    }
}

// ─── Dependency Graph Node ──────────────────────────────────────────────────

#[derive(Debug)]
pub struct GraphNode {
    pub slot: TypeSlot,
    /// How to compute this slot's type once dependencies are met.
    pub rule: ResolutionRule,
    /// Slots that this node depends on (must be resolved first).
    pub depends_on: HashSet<TypeSlot>,
    /// The resolved type (filled in during topological traversal).
    pub resolved: Option<RosyType>,
    /// Where this slot was declared (VARIABLE statement source location).
    pub declared_at: Option<SourceLocation>,
    /// Where the assignment that established the type inference rule is.
    pub assigned_at: Option<SourceLocation>,
    /// Fox `VARIABLE X mem d1 d2…` extra dimension count. Unused arrays with
    /// extra dims stay ANY cells (COSY scratch/maps); assigned arrays infer.
    pub extra_dims: usize,
    /// Fox `VARIABLE name 1` with no further dimensions: one real cell.
    /// A bigger memory size can hold a DA, so those stay ANY when untyped.
    pub unit_cell: bool,
    /// Typed ANY only because it is passed into an ANY procedure argument,
    /// which in fox means it holds a series (`SC_D2 DX DY DZ D2SER`).
    pub any_arg_cell: bool,
    /// Read as `name|0` somewhere: a Taylor constant term, so a series.
    pub coef_read: bool,
    /// Some assignment uses derive or a DA/CD value.
    pub saw_da: bool,
    /// Some assignment builds the cell with `&`.
    pub saw_vec: bool,
    /// Every slot referenced by any assignment, including ones that did not
    /// win the recipe.
    pub seen_deps: HashSet<TypeSlot>,
    /// Slots whose value survives into this cell. `Y := PHI` flows PHI.
    /// `CONS(ALPHA)` and `OUTPUT|1` do not: those results are reals.
    pub series_flow: HashSet<TypeSlot>,
    /// Parentheses or `VELSET` index this cell. A 0-d ANY that is indexed
    /// is a COSY array (`M(I)`), so it cannot become a scalar DA.
    pub indexed: bool,
    /// `TYPE(name)` reads the runtime kind. Those cells stay ANY so an empty
    /// real still looks empty. `FMMDOWN` uses that to skip index 0.
    pub type_probed: bool,
    /// `WRITE` prints this cell (or an expression of it), so its runtime kind
    /// shows: a DA holding 7 prints a coefficient table where COSY prints 7.
    pub kind_observed: bool,
    /// `WRITE` prints an element of this cell (`WRITE 6 V|I`): the index of
    /// each such read. COSY reads a real as a vector of length one (`X|1`
    /// is X, `X|2` is out of bound), so with a real index the element is
    /// the same number whether the cell holds a real or a vector, and the
    /// read does not show the kind. A vector index does (`X|(1&1)` is a
    /// real on a real, a vector on a vector), as does any read of a DA.
    pub element_reads: Vec<ExprRecipe>,
    /// `READ unit name` stores into this cell (a real or a string, by the
    /// text), or `READB unit name` (the kind of the record). Typed in
    /// `type_read_dests` once every assignment is known.
    pub read_dest: bool,
    /// Every assignment recipe, kept so a later real-vector promotion can
    /// retype readers (`x1 := x1i|s`) that were locked to ANY too early.
    pub assign_recipes: Vec<ExprRecipe>,
}

/// How a recipe sits relative to one unresolved slot.
enum Arm {
    /// The recipe is exactly that slot.
    Slot,
    /// A scalar string, or a concat that includes one.
    String,
    /// A number, a vector, or a use that is not string glue.
    Number,
    /// ANY, or not known yet. Does not prove a string.
    Neutral,
}

fn type_arm(t: RosyType) -> Arm {
    if t.is_any() {
        return Arm::Neutral;
    }
    if t.dimensions == 0 && t.base_type == rosy_lib::RosyBaseType::ST {
        return Arm::String;
    }
    Arm::Number
}

fn merge_arm(a: Arm, b: Arm) -> Arm {
    match (a, b) {
        (Arm::Number, _) | (_, Arm::Number) => Arm::Number,
        (Arm::String, Arm::Slot | Arm::String | Arm::Neutral)
        | (Arm::Slot | Arm::Neutral, Arm::String) => Arm::String,
        (Arm::Slot, Arm::Slot) => Arm::Slot,
        (Arm::Slot, Arm::Neutral) | (Arm::Neutral, Arm::Slot) | (Arm::Neutral, Arm::Neutral) => {
            Arm::Neutral
        }
    }
}

fn shallow_type(recipe: &ExprRecipe, nodes: &HashMap<TypeSlot, GraphNode>) -> Option<RosyType> {
    match recipe {
        ExprRecipe::Literal(t) => Some(*t),
        ExprRecipe::Variable(s) | ExprRecipe::IndexedVariable(s, _) => {
            nodes.get(s).and_then(|n| n.resolved)
        }
        _ => None,
    }
}

fn arm_of(recipe: &ExprRecipe, slot: &TypeSlot, nodes: &HashMap<TypeSlot, GraphNode>) -> Arm {
    match recipe {
        ExprRecipe::Literal(t) => type_arm(*t),
        ExprRecipe::Unknown(_) => Arm::Neutral,
        ExprRecipe::Variable(s) if s == slot => Arm::Slot,
        ExprRecipe::Variable(s) => nodes
            .get(s)
            .and_then(|n| n.resolved)
            .map(type_arm)
            .unwrap_or(Arm::Neutral),
        ExprRecipe::IndexedVariable(s, _) if s == slot => Arm::Number,
        ExprRecipe::IndexedVariable(s, _) => nodes
            .get(s)
            .and_then(|n| n.resolved)
            .map(type_arm)
            .unwrap_or(Arm::Neutral),
        ExprRecipe::Concat(left, right) => {
            merge_arm(arm_of(left, slot, nodes), arm_of(right, slot, nodes))
        }
        ExprRecipe::BinaryOp { left, right, .. } => {
            if left.references_slot(slot) || right.references_slot(slot) {
                Arm::Number
            } else {
                match merge_arm(arm_of(left, slot, nodes), arm_of(right, slot, nodes)) {
                    // `+` and friends do not produce a string.
                    Arm::String => Arm::Neutral,
                    other => other,
                }
            }
        }
        ExprRecipe::UnaryIntrinsic { name, inner } => {
            if inner.references_slot(slot) {
                return Arm::Number;
            }
            shallow_type(inner, nodes)
                .and_then(|t| rosy_lib::unary_return_type(name, &t))
                .map(type_arm)
                .unwrap_or(Arm::Neutral)
        }
        ExprRecipe::WithDimensions(inner, _) => {
            if inner.references_slot(slot) {
                Arm::Number
            } else {
                Arm::Neutral
            }
        }
    }
}

// ─── Scope Context (used during graph construction) ─────────────────────────

/// Tracks what's been declared so far in a scope during the discovery walk.
#[derive(Debug, Clone, Default)]
pub struct ScopeContext {
    pub scope_path: Vec<String>,
    /// Maps variable name → its TypeSlot.
    pub variables: NameMap<TypeSlot>,
    /// Maps function name → (return_type_slot, vec of (arg_name, arg_slot)).
    pub functions: NameMap<(TypeSlot, Vec<(String, TypeSlot)>)>,
    /// Maps procedure name → vec of (arg_name, arg_slot).
    pub procedures: NameMap<Vec<(String, TypeSlot)>>,
}

// ─── Type Resolver ──────────────────────────────────────────────────────────

pub struct TypeResolver {
    /// All nodes in the dependency graph, keyed by their slot.
    pub nodes: HashMap<TypeSlot, GraphNode>,
    /// Procedure argument, and the slots named by the actual argument.
    /// `BFIELD Y(i)` records `Y` so a series argument types the formal as DA.
    pub call_arg_deps: Vec<(TypeSlot, Vec<TypeSlot>)>,
    /// (formal, cell) for arguments that are a bare cell: `RAD(OUTPUT(1),L)`.
    pub call_arg_cells: Vec<(TypeSlot, TypeSlot)>,
    /// (formal, variable) for arguments that are a whole variable, `CS Y`:
    /// if that variable is an array, the formal holds the array.
    pub call_arg_whole: Vec<(TypeSlot, TypeSlot)>,
    /// Assignments to a procedure or function argument inside its body,
    /// explicit (fox) formals included: COSY passes arguments by reference,
    /// so what the callee stores there lands in the caller's variable.
    pub formal_writes: HashMap<TypeSlot, Vec<ExprRecipe>>,
    /// Assignments to an explicitly typed cell (a fox `VARIABLE V 100 3`
    /// array, a fox function's result), which `assign_recipes` leaves out.
    pub explicit_stores: HashMap<TypeSlot, Vec<ExprRecipe>>,
    /// Cells that can hold a CM, a CD or a vector, filled once types are
    /// resolved ([`Self::cells_with_wide_kinds`]). Shared with every
    /// `CONS`/`INT`/`NINT` call that reads one of its own slots
    /// (`IntrinsicCallExpr::note_wide_arg`): of an untyped cell, their result
    /// is a real unless the cell is in this set.
    pub wide_kinds: Rc<RefCell<WideKinds>>,
}

impl Default for TypeResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeResolver {
    pub fn new() -> Self {
        TypeResolver {
            nodes: HashMap::new(),
            call_arg_deps: Vec::new(),
            call_arg_cells: Vec::new(),
            call_arg_whole: Vec::new(),
            formal_writes: HashMap::new(),
            explicit_stores: HashMap::new(),
            wide_kinds: Rc::new(RefCell::new(WideKinds::default())),
        }
    }

    // ─── Public entry point ─────────────────────────────────────────────

    /// Run type resolution on a program. Mutates the AST in place.
    /// Returns the resolver (with all resolved graph nodes) and a list of
    /// warning messages (e.g. unused variables). The caller can inspect
    /// `resolver.nodes` for resolved types, declaration locations, etc.
    pub fn resolve(program: &mut Program) -> Result<(TypeResolver, Vec<RosyError>)> {
        let mut resolver = TypeResolver::new();
        let mut ctx = ScopeContext::default();

        // Phase 1: Walk AST, discover all slots and build dependency graph
        resolver.discover_slots(&program.statements, &mut ctx)?;
        resolver.type_read_dests();

        // Phase 2: Topological sort + resolve
        let warnings = resolver.topological_resolve()?;
        resolver.widen_kind_preserving_intrinsics();

        // Oracle for type inference: drop every static guess.
        if crate::compiler::options::dynamic_types() {
            resolver.force_any();
        }

        // Phase 3: Apply resolved types back to the AST
        resolver.apply_to_ast(&mut program.statements, &[])?;

        Ok((resolver, warnings))
    }

    /// Retype every resolved slot as `ANY`, keeping its dimensions.
    fn force_any(&mut self) {
        for node in self.nodes.values_mut() {
            if let Some(t) = node.resolved {
                node.resolved = Some(RosyType::new(rosy_lib::RosyBaseType::ANY, t.dimensions));
            }
        }
    }

    /// Print every graph node the resolver already holds (type, rule, origin).
    /// Does not compute anything new — this is the same data LSP inlays use.
    pub fn dump_resolution(&self) {
        let mut nodes: Vec<&GraphNode> = self.nodes.values().collect();
        nodes.sort_by_key(|n| n.slot.to_string());
        eprintln!("  type resolution ({} slots)", nodes.len());
        for node in nodes {
            eprintln!("  ── {}", node.slot);
            match &node.resolved {
                Some(t) => eprintln!("     type:      {t}"),
                None => eprintln!("     type:      (unresolved)"),
            }
            match &node.rule {
                ResolutionRule::Explicit(t) => {
                    eprintln!("     rule:      explicit {t}");
                }
                ResolutionRule::InferredFrom { recipe, reason } => {
                    eprintln!("     rule:      inferred  {reason}");
                    eprintln!("     recipe:    {recipe}");
                }
                ResolutionRule::Mirror { source, reason } => {
                    eprintln!("     rule:      mirror    {reason}");
                    eprintln!("     source:    {source}");
                }
                ResolutionRule::Unresolved => {
                    eprintln!("     rule:      unresolved");
                }
            }
            if let Some(loc) = &node.declared_at {
                eprintln!("     declared:  {loc}");
            }
            if let Some(loc) = &node.assigned_at {
                eprintln!("     assigned:  {loc}");
            }
            if node.extra_dims > 0 {
                eprintln!("     extra_dims: {}", node.extra_dims);
            }
            if !node.depends_on.is_empty() {
                let mut deps: Vec<String> = node.depends_on.iter().map(|d| d.to_string()).collect();
                deps.sort();
                eprintln!("     depends:   {}", deps.join(", "));
            }
        }
    }

    // ─── Graph Infrastructure ───────────────────────────────────────────

    /// Insert a node for a slot. If it has an explicit type, mark it resolved.
    pub fn insert_slot(
        &mut self,
        slot: TypeSlot,
        explicit_type: Option<&RosyType>,
        declared_at: Option<SourceLocation>,
    ) {
        if let Some(t) = explicit_type {
            self.nodes.insert(
                slot.clone(),
                GraphNode {
                    slot,
                    rule: ResolutionRule::Explicit(*t),
                    depends_on: HashSet::new(),
                    resolved: Some(*t),
                    declared_at,
                    assigned_at: None,
                    extra_dims: 0,
                    unit_cell: false,
                    any_arg_cell: false,
                    coef_read: false,
                    saw_da: false,
                    saw_vec: false,
                    seen_deps: HashSet::new(),
                    series_flow: HashSet::new(),
                    indexed: false,
                    type_probed: false,
                    kind_observed: false,
                    element_reads: Vec::new(),
                    read_dest: false,
                    assign_recipes: Vec::new(),
                },
            );
        } else {
            // Placeholder — rule and deps will be set by discover_dependencies
            self.nodes.entry(slot.clone()).or_insert_with(|| GraphNode {
                slot,
                rule: ResolutionRule::Unresolved,
                depends_on: HashSet::new(),
                resolved: None,
                declared_at,
                assigned_at: None,
                extra_dims: 0,
                unit_cell: false,
                any_arg_cell: false,
                coef_read: false,
                saw_da: false,
                saw_vec: false,
                seen_deps: HashSet::new(),
                series_flow: HashSet::new(),
                indexed: false,
                type_probed: false,
                kind_observed: false,
                element_reads: Vec::new(),
                read_dest: false,
                assign_recipes: Vec::new(),
            });
        }
    }

    pub fn note_indexed(&mut self, slot: &TypeSlot) {
        if let Some(node) = self.nodes.get_mut(slot) {
            node.indexed = true;
        }
    }

    /// Remember a RHS that is not plain real arithmetic.
    /// Explicit cells are left alone.
    pub fn note_assignment(
        &mut self,
        slot: &TypeSlot,
        recipe: &ExprRecipe,
        deps: &HashSet<TypeSlot>,
    ) {
        let mut flow = HashSet::new();
        let mut indexed = Vec::new();
        recipe.collect_series_flow(&mut flow, &mut indexed);
        for used in &indexed {
            self.note_indexed(used);
        }
        if matches!(slot, TypeSlot::Argument(..)) {
            self.formal_writes
                .entry(slot.clone())
                .or_default()
                .push(recipe.clone());
        }
        let Some(node) = self.nodes.get_mut(slot) else {
            return;
        };
        if matches!(node.rule, ResolutionRule::Explicit(_)) {
            self.explicit_stores
                .entry(slot.clone())
                .or_default()
                .push(recipe.clone());
            return;
        }
        node.assign_recipes.push(recipe.clone());
        match recipe.open_kind() {
            OpenKind::Da => node.saw_da = true,
            OpenKind::Vec => node.saw_vec = true,
            OpenKind::Plain => {}
        }
        node.seen_deps.extend(deps.iter().cloned());
        node.series_flow.extend(flow);
    }

    /// A statement that stores a value of a known kind into a bare cell:
    /// `READS`, `ARGGET` and `SUBSTR` store a string, `LTRUE` / `LFALSE` a
    /// logical, `READ` a real or a string depending on the text (ANY), and
    /// `READB` whatever kind the record holds (ANY).
    /// Without this the cell had no inference edge and defaulted to RE.
    /// Another store of a different kind makes the cell ANY, as for two
    /// assignments. Indexed destinations and explicit types are left alone.
    pub fn note_dest_store(
        &mut self,
        name: &str,
        num_indices: usize,
        ty: RosyType,
        reason: &str,
        ctx: &ScopeContext,
        source_location: SourceLocation,
    ) {
        if num_indices > 0 {
            return;
        }
        let Some(slot) = ctx.variables.get(name).cloned() else {
            return;
        };
        if self
            .nodes
            .get(&slot)
            .is_none_or(|n| matches!(n.rule, ResolutionRule::Explicit(_)))
        {
            return;
        }
        if ty.is_any() {
            if let Some(node) = self.nodes.get_mut(&slot) {
                node.read_dest = true;
            }
            return;
        }
        self.note_assignment(&slot, &ExprRecipe::Literal(ty), &HashSet::new());
        let cosy = syntax_config::is_cosy_syntax();
        let previous = match &self.nodes[&slot].rule {
            ResolutionRule::InferredFrom { recipe, .. } => Some(self.evaluate_recipe(recipe)),
            _ => None,
        };
        let resolved = self.nodes[&slot].resolved;
        let node = self.nodes.get_mut(&slot).unwrap();
        let next = if let Some(cur) = resolved {
            (cosy && cur != ty && !cur.is_any()).then(RosyType::ANY)
        } else {
            match (&node.rule, previous) {
                (ResolutionRule::Unresolved, _) => {
                    node.rule = ResolutionRule::InferredFrom {
                        recipe: ExprRecipe::Literal(ty),
                        reason: reason.to_string(),
                    };
                    node.depends_on.clear();
                    node.assigned_at = Some(source_location);
                    None
                }
                // `S := 5; READS 21 S`: a real, then a string.
                (ResolutionRule::InferredFrom { .. }, Some(Ok(t))) if t == ty => None,
                (ResolutionRule::InferredFrom { .. }, _) if cosy => Some(RosyType::ANY()),
                _ => None,
            }
        };
        // `next` is only ever ANY: this store and another of a different kind.
        if let Some(next_ty) = next {
            node.rule = ResolutionRule::InferredFrom {
                recipe: ExprRecipe::Literal(next_ty),
                reason: "reused as multiple types".to_string(),
            };
            node.resolved = Some(next_ty);
            node.depends_on.clear();
        }
    }

    /// `name|0` or `name(i)|0` is a Taylor coefficient, not a vector element.
    pub fn note_coef_cell(&mut self, slot: &TypeSlot) {
        let Some(node) = self.nodes.get_mut(slot) else {
            return;
        };
        // Recorded even on an explicit cell: a fox formal is explicit ANY, and
        // its callers' cells still learn from it (series_from_coef_formals).
        node.coef_read = true;
        if matches!(node.rule, ResolutionRule::Explicit(_)) {
            return;
        }
        node.saw_da = true;
    }

    /// `TYPE(name)` or `TYPE(name(i))` keeps that cell as ANY.
    pub fn note_type_probe(&mut self, slot: &TypeSlot) {
        if let Some(node) = self.nodes.get_mut(slot) {
            node.type_probed = true;
        }
    }

    /// Walk an expression for `TYPE(cell)` so the FMM scatter stays a cell.
    pub fn note_type_probes(&mut self, expr: &Expr, ctx: &ScopeContext) {
        match &expr.inner {
            ExprKind::Intrinsic(call) => {
                if call.name.eq_ignore_ascii_case("TYPE") {
                    for arg in &call.args {
                        if let Some(slot) = Self::base_slot(arg, ctx) {
                            self.note_type_probe(&slot);
                        }
                    }
                }
                for arg in &call.args {
                    self.note_type_probes(arg, ctx);
                }
            }
            ExprKind::Binary(bin) => {
                self.note_type_probes(&bin.left, ctx);
                self.note_type_probes(&bin.right, ctx);
            }
            ExprKind::Neg(neg) => self.note_type_probes(&neg.operand, ctx),
            ExprKind::Not(not) => self.note_type_probes(&not.operand, ctx),
            ExprKind::Var(var) => {
                if (!var.identifier.paren_groups.is_empty()
                    || !var.identifier.bracket_indices.is_empty())
                    && let Some(slot) = ctx.variables.get(&var.identifier.name)
                {
                    self.note_indexed(slot);
                }
                for group in &var.identifier.paren_groups {
                    for index in group {
                        self.note_type_probes(index, ctx);
                    }
                }
                for index in &var.identifier.bracket_indices {
                    self.note_type_probes(index, ctx);
                }
            }
            ExprKind::Da(da) => self.note_type_probes(&da.index, ctx),
            ExprKind::Cd(cd) => self.note_type_probes(&cd.index, ctx),
            ExprKind::Ident(_)
            | ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::String(_) => {}
        }
    }

    /// `WRITE 6 Y` or `WRITE 6 Y+1`: the printed value shows Y's runtime
    /// kind. Index expressions and real-result intrinsics (`CONS(Y)`,
    /// `TYPE(Y)`, `VMAX(V)`) print a real whatever Y holds, so they don't
    /// count. `reopen_mixed_reals` keeps such a cell untyped when it holds a
    /// real at one time and a DA or vector at another.
    pub fn note_observed(&mut self, expr: &Expr, ctx: &ScopeContext) {
        let mark = |name: &str, nodes: &mut HashMap<TypeSlot, GraphNode>| {
            if let Some(slot) = ctx.variables.get(name)
                && let Some(node) = nodes.get_mut(slot)
            {
                node.kind_observed = true;
            }
        };
        match &expr.inner {
            ExprKind::Var(var) => mark(&var.identifier.name, &mut self.nodes),
            ExprKind::Ident(ident) => mark(&ident.name, &mut self.nodes),
            ExprKind::Binary(bin) if bin.op == rosy_lib::BinaryOp::Extract => {
                // An element of a plain cell: keep the index, the kind pass
                // decides (see `element_reads`). Anything else on the left
                // is observed as before.
                let cell = match &bin.left.inner {
                    ExprKind::Var(var)
                        if var.identifier.paren_groups.is_empty()
                            && var.identifier.bracket_indices.is_empty() =>
                    {
                        ctx.variables.get(&var.identifier.name).cloned()
                    }
                    ExprKind::Ident(ident) => ctx.variables.get(&ident.name).cloned(),
                    _ => None,
                };
                match cell {
                    Some(slot) if self.nodes.contains_key(&slot) => {
                        let index =
                            self.build_expr_recipe(&bin.right, ctx, &mut HashSet::new());
                        self.nodes.get_mut(&slot).unwrap().element_reads.push(index);
                    }
                    _ => self.note_observed(&bin.left, ctx),
                }
            }
            ExprKind::Binary(bin) => {
                self.note_observed(&bin.left, ctx);
                self.note_observed(&bin.right, ctx);
            }
            ExprKind::Neg(neg) => self.note_observed(&neg.operand, ctx),
            ExprKind::Not(not) => self.note_observed(&not.operand, ctx),
            ExprKind::Intrinsic(call) => {
                if !real_result_intrinsic(&call.name) {
                    for arg in &call.args {
                        self.note_observed(arg, ctx);
                    }
                }
            }
            ExprKind::Da(_)
            | ExprKind::Cd(_)
            | ExprKind::Number(_)
            | ExprKind::Boolean(_)
            | ExprKind::String(_) => {}
        }
    }

    // ─── Phase 1: Discovery ─────────────────────────────────────────────

    /// Walk the AST, creating graph nodes for every type slot and recording
    /// their dependencies.
    pub fn discover_slots(
        &mut self,
        statements: &[Statement],
        ctx: &mut ScopeContext,
    ) -> Result<()> {
        // First pass: register all declarations so we know what exists
        for stmt in statements {
            self.register_typeslot_declaration(stmt, ctx)?;
        }

        // Second pass: discover dependencies from assignments and call sites
        for stmt in statements {
            self.discover_dependencies(stmt, ctx)?;
        }

        Ok(())
    }

    /// Register a declaration, creating graph nodes for its type slots.
    pub fn register_typeslot_declaration(
        &mut self,
        stmt: &Statement,
        ctx: &mut ScopeContext,
    ) -> Result<()> {
        syntax_config::with_path(stmt.source_location.file.as_deref(), || {
            stmt.inner
                .register_typeslot_declaration(self, ctx, stmt.source_location.clone())
                .unwrap_or(Ok(()))
        })
    }

    /// Walk statements looking for assignments and call sites to establish dependencies.
    pub fn discover_dependencies(
        &mut self,
        stmt: &Statement,
        ctx: &mut ScopeContext,
    ) -> Result<()> {
        syntax_config::with_path(stmt.source_location.file.as_deref(), || {
            stmt.inner
                .wire_inference_edges(self, ctx, stmt.source_location.clone())
                .unwrap_or(Ok(()))
        })
    }

    /// Recursively walk an expression tree looking for function calls.
    /// For each one found, wire up call-site argument dependencies.
    pub fn discover_expr_function_calls(&mut self, expr: &Expr, ctx: &ScopeContext) -> Result<()> {
        expr.inner
            .discover_expr_function_calls(self, ctx)
            .unwrap_or(Ok(()))
    }

    /// For a call site like `F(X, Y)`, if `F` has untyped parameters, add
    /// dependencies from the parameter slots to the argument expressions.
    pub fn discover_call_site_deps(
        &mut self,
        name: &str,
        args: &[Expr],
        is_function: bool,
        ctx: &ScopeContext,
    ) -> Result<()> {
        let param_slots: Option<Vec<(String, TypeSlot)>> = if is_function {
            ctx.functions.get(name).map(|(_, params)| params.clone())
        } else {
            ctx.procedures.get(name).cloned()
        };

        if let Some(params) = &param_slots {
            for (i, arg_expr) in args.iter().enumerate() {
                if let Some((_, param_slot)) = params.get(i) {
                    let mut arg_deps = HashSet::new();
                    let recipe = self.build_expr_recipe(arg_expr, ctx, &mut arg_deps);
                    let mut flow = HashSet::new();
                    let mut indexed = Vec::new();
                    recipe.collect_series_flow(&mut flow, &mut indexed);
                    for used in &indexed {
                        self.note_indexed(used);
                    }
                    if let ExprRecipe::Variable(cell) | ExprRecipe::IndexedVariable(cell, _) =
                        &recipe
                    {
                        self.call_arg_cells.push((param_slot.clone(), cell.clone()));
                    }
                    if let ExprRecipe::Variable(cell) = &recipe {
                        self.call_arg_whole.push((param_slot.clone(), cell.clone()));
                    }
                    self.call_arg_deps
                        .push((param_slot.clone(), flow.into_iter().collect()));
                }
                if let Some((_, param_slot)) = params.get(i) {
                    // Only update if the parameter slot is unresolved
                    if let Some(param_node) = self.nodes.get(param_slot) {
                        if param_node.resolved.is_some() {
                            continue;
                        }
                    } else {
                        continue;
                    }

                    // Build recipe for the argument expression
                    let mut deps = HashSet::new();
                    let recipe = self.build_expr_recipe(arg_expr, ctx, &mut deps);

                    let node = self.nodes.get_mut(param_slot).unwrap();
                    node.rule = ResolutionRule::InferredFrom {
                        recipe,
                        reason: format!("inferred from argument {} at call site", i + 1),
                    };
                    node.depends_on = deps;
                }
            }
        }

        // Fox: passing a cell into an ANY argument (MGF F, POTI P) means
        // that cell must hold DA. Don't leave it as leftover RE.
        // The inverse also applies: an untyped / ANY fox cell passed into a
        // concrete parameter (SNM's DA map) takes that parameter's type.
        if syntax_config::is_cosy_syntax() {
            if let Some(params) = &param_slots {
                for (i, arg_expr) in args.iter().enumerate() {
                    let Some(name) = arg_expr.as_bare_variable_name() else {
                        continue;
                    };
                    let Some((_, param_slot)) = params.get(i) else {
                        continue;
                    };
                    let param_ty = self.nodes.get(param_slot).and_then(|n| n.resolved);
                    let Some(var_slot) = ctx.variables.get(name).cloned() else {
                        continue;
                    };
                    let Some(node) = self.nodes.get_mut(&var_slot) else {
                        continue;
                    };
                    match param_ty {
                        Some(t) if t.is_any() => {
                            // `VARIABLE relg 1` is one real. Stamping it ANY
                            // makes every later multiply a dynamic call.
                            // Larger cells (DA) still take the ANY stamp.
                            if node.resolved.is_none() && !node.unit_cell {
                                node.resolved = Some(RosyType::ANY());
                                node.rule = ResolutionRule::InferredFrom {
                                    recipe: ExprRecipe::Literal(RosyType::ANY()),
                                    reason: "passed to ANY procedure argument".into(),
                                };
                                node.depends_on.clear();
                                node.any_arg_cell = true;
                            }
                        }
                        Some(t) => {
                            let refine = node.resolved.map(|cur| cur.is_any()).unwrap_or(true);
                            if refine {
                                node.resolved = Some(t);
                                node.rule = ResolutionRule::InferredFrom {
                                    recipe: ExprRecipe::Literal(t),
                                    reason: format!(
                                        "inferred from typed argument {} at call site",
                                        i + 1
                                    ),
                                };
                                node.depends_on.clear();
                            }
                        }
                        None => {}
                    }
                }
            }
        }

        Ok(())
    }

    /// Build an ExprRecipe from an AST expression, collecting dependency slots.
    pub fn build_expr_recipe(
        &self,
        expr: &Expr,
        ctx: &ScopeContext,
        deps: &mut HashSet<TypeSlot>,
    ) -> ExprRecipe {
        expr.inner.build_expr_recipe(self, ctx, deps)
    }

    // ─── Phase 2: Topological Resolution ────────────────────────────────

    /// An unresolved fox scalar is a string when every use is `&` beside text.
    /// `1 & X` stays a real. A bare `Y := X` stays a real.
    fn unresolved_string_glue(
        nodes: &HashMap<TypeSlot, GraphNode>,
        slot: &TypeSlot,
        dependents: &HashMap<TypeSlot, Vec<TypeSlot>>,
    ) -> bool {
        let Some(deps) = dependents.get(slot) else {
            return false;
        };
        let mut saw_string = false;
        for dep in deps {
            let Some(node) = nodes.get(dep) else {
                continue;
            };
            let ResolutionRule::InferredFrom { recipe, .. } = &node.rule else {
                continue;
            };
            if !recipe.references_slot(slot) {
                continue;
            }
            match arm_of(recipe, slot, nodes) {
                Arm::String => saw_string = true,
                Arm::Slot | Arm::Number | Arm::Neutral => return false,
            }
        }
        saw_string
    }

    /// Process nodes whose dependencies are all resolved first, resolve them,
    /// then process their dependents, and so on. One pass — no iteration.
    /// Returns a list of warning messages for unused variables.
    pub fn topological_resolve(&mut self) -> Result<Vec<RosyError>> {
        // Build reverse dependency map: slot → set of slots that depend on it
        let mut dependents: HashMap<TypeSlot, Vec<TypeSlot>> = HashMap::new();
        let mut in_degree: HashMap<TypeSlot, usize> = HashMap::new();

        for (slot, node) in &self.nodes {
            // Only count edges to slots that exist in the graph
            let real_deps: usize = node
                .depends_on
                .iter()
                .filter(|d| self.nodes.contains_key(d))
                .count();
            in_degree.insert(slot.clone(), real_deps);

            for dep in node
                .depends_on
                .iter()
                .filter(|dep| self.nodes.contains_key(dep))
            {
                dependents
                    .entry(dep.clone())
                    .or_default()
                    .push(slot.clone());
            }
        }

        // Seed the queue with all nodes that have in-degree 0
        let mut queue: VecDeque<TypeSlot> = VecDeque::new();
        for (slot, _) in in_degree.iter().filter(|(_, degree)| **degree == 0) {
            queue.push_back(slot.clone());
        }

        let warnings: Vec<RosyError> = Vec::new();
        let mut warned_slots: HashSet<TypeSlot> = HashSet::new();
        while let Some(slot) = queue.pop_front() {
            // Resolve this node if not already resolved
            if self.nodes.get(&slot).is_none_or(|n| n.resolved.is_none()) {
                // Check if this is an unused variable (Unresolved rule, nothing depends on it)
                let is_unused = {
                    let node = self.nodes.get(&slot);
                    node.is_some_and(|n| {
                        matches!(n.rule, ResolutionRule::Unresolved)
                            && matches!(n.slot, TypeSlot::Variable(..) | TypeSlot::Argument(..))
                    })
                };

                if is_unused {
                    // 0-d untyped fox scalars default to RE. Extra-dimension
                    // fox arrays that were never assigned stay ANY cells so
                    // COSY maps/scratch (written only by library procedures)
                    // can still hold DA.
                    let extra_dims = self.nodes.get(&slot).map(|n| n.extra_dims).unwrap_or(0);
                    let is_fox = self
                        .nodes
                        .get(&slot)
                        .and_then(|n| n.declared_at.as_ref())
                        .and_then(|l| l.file.as_deref())
                        .is_some_and(syntax_config::is_fox_path);
                    let fox_array = extra_dims > 0 && is_fox;
                    let string_glue = is_fox
                        && !fox_array
                        && Self::unresolved_string_glue(&self.nodes, &slot, &dependents);
                    let default_type = if fox_array {
                        RosyType::new(rosy_lib::RosyBaseType::ANY, extra_dims)
                    } else if string_glue {
                        RosyType::ST()
                    } else {
                        RosyType::RE()
                    };
                    let reason = if fox_array {
                        "unassigned fox array defaults to ANY cells"
                    } else if string_glue {
                        "untyped fox name used only in string concatenation"
                    } else {
                        "untyped variables default to RE"
                    };
                    let node = self.nodes.get_mut(&slot).unwrap();
                    node.resolved = Some(default_type);
                    node.rule = ResolutionRule::InferredFrom {
                        recipe: ExprRecipe::Literal(default_type),
                        reason: reason.to_string(),
                    };
                    warned_slots.insert(slot.clone());
                } else {
                    self.resolve_node(&slot)?;
                }
            }
            // Decrement in-degree for all dependents
            if let Some(deps) = dependents.get(&slot) {
                for dep_slot in deps {
                    if let Some(deg) = in_degree.get_mut(dep_slot) {
                        *deg = deg.saturating_sub(1);
                        if *deg == 0 {
                            queue.push_back(dep_slot.clone());
                        }
                    }
                }
            }
        }

        // Leftovers are cycles (SPOS := SF; SF := SPOS+SLOC) or dest-only
        // cells (MGF F). COSY cells are untyped; ANY keeps DA in them.
        let leftover_fox: Vec<TypeSlot> = self
            .nodes
            .values()
            .filter(|n| {
                n.resolved.is_none()
                    && !warned_slots.contains(&n.slot)
                    && n.declared_at
                        .as_ref()
                        .and_then(|l| l.file.as_deref())
                        .is_some_and(syntax_config::is_fox_path)
            })
            .map(|n| n.slot.clone())
            .collect();
        if !leftover_fox.is_empty() {
            self.resolve_real_cycles(&leftover_fox);
        }
        self.reopen_mixed_reals();
        self.sync_mirrors();
        if self
            .nodes
            .values()
            .all(|n| n.resolved.is_some() || warned_slots.contains(&n.slot))
        {
            return Ok(warnings);
        }

        let unresolved: Vec<&GraphNode> = self
            .nodes
            .values()
            .filter(|n| n.resolved.is_none() && !warned_slots.contains(&n.slot))
            .collect();

        if unresolved.is_empty() {
            return Ok(warnings);
        }

        self.build_resolution_error(&unresolved)
    }

    /// Build a detailed error message for unresolved type slots.
    fn build_resolution_error(&self, unresolved: &[&GraphNode]) -> Result<Vec<RosyError>> {
        // Partition into cycle nodes (have unresolved deps) vs no-info nodes
        let mut cycle_slots: Vec<&TypeSlot> = unresolved
            .iter()
            .filter(|n| {
                n.depends_on
                    .iter()
                    .any(|d| self.nodes.get(d).is_some_and(|dn| dn.resolved.is_none()))
            })
            .map(|n| &n.slot)
            .collect();

        let mut no_info_slots: Vec<&TypeSlot> = unresolved
            .iter()
            .filter(|n| {
                !n.depends_on
                    .iter()
                    .any(|d| self.nodes.get(d).is_some_and(|dn| dn.resolved.is_none()))
            })
            .map(|n| &n.slot)
            .collect();

        // Source-order sorter: prefer `declared_at`, fall back to `assigned_at`
        // (variables introduced by `:=` only carry `assigned_at`). Slots with no
        // location go last, in slot-name order so output stays deterministic.
        let order_key = |slot: &&TypeSlot| -> Option<(usize, usize)> {
            let node = self.nodes.get(*slot)?;
            let loc = node.declared_at.as_ref().or(node.assigned_at.as_ref())?;
            Some((loc.line, loc.col))
        };
        let by_source = |a: &&TypeSlot, b: &&TypeSlot| match (order_key(a), order_key(b)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => format!("{}", a).cmp(&format!("{}", b)),
        };
        cycle_slots.sort_by(by_source);
        no_info_slots.sort_by(by_source);

        let total = unresolved.len();
        let mut msg = format!(
            "\n╭─ Type Resolution Failed ─────────────────────────────────\n│\n│  {} unresolved type{} found:\n│",
            total,
            if total == 1 { "" } else { "s" }
        );

        // Report cycle errors
        if !cycle_slots.is_empty() {
            msg.push_str("\n│  🔄 Circular dependencies detected:");
            msg.push_str("\n│");
            for slot in &cycle_slots {
                let node = self.nodes.get(slot).unwrap();
                let dep_names: Vec<String> = node
                    .depends_on
                    .iter()
                    .filter(|d| self.nodes.get(*d).is_some_and(|n| n.resolved.is_none()))
                    .map(|d| format!("{}", d))
                    .collect();
                msg.push_str(&format!("\n│    ✗ {} depends on:", slot,));
                for dep in &dep_names {
                    msg.push_str(&format!("\n│        → {}", dep));
                }
                // Include source locations if available
                if let Some(loc) = &node.declared_at {
                    msg.push_str(&format!("\n│        📍 Declared at: {}", loc));
                }
                if let Some(loc) = &node.assigned_at {
                    msg.push_str(&format!("\n│        📍 Assigned at: {}", loc));
                }
                // Include the resolution rule reason if available
                if let Some(reason) = Self::rule_reason(&node.rule) {
                    msg.push_str(&format!("\n│        ({})", reason));
                }
            }
            msg.push_str("\n│");
            msg.push_str("\n│    Break the cycle by adding an explicit type annotation");
            msg.push_str("\n│    to at least one of the slots above.");
            msg.push_str("\n│");
        }

        // Report no-info errors
        for slot in &no_info_slots {
            let node = self.nodes.get(slot).unwrap();
            let reason_hint = Self::rule_reason(&node.rule)
                .map(|r| format!("\n\x20   • Attempted: {}", r))
                .unwrap_or_default();
            let hint = match slot {
                TypeSlot::Variable(scope, name) => {
                    let scope_str = if scope.is_empty() {
                        "global scope".to_string()
                    } else {
                        format!("'{}'", scope.join(" > "))
                    };
                    let decl_hint = node
                        .declared_at
                        .as_ref()
                        .map(|loc| format!("\n\x20   • Declared at: {}", loc))
                        .unwrap_or_default();
                    format!(
                        "  ✗ Could not determine the type of variable '{}' (in {})\n\
                         \x20   • It is declared but never assigned a value with a known type.{}{}\n\
                         \x20   • Try assigning it a value (e.g. {} := 0;) or adding an explicit type.\n\
                         \x20   → Add an explicit type: VARIABLE (RE) {} ;",
                        name, scope_str, decl_hint, reason_hint, name, name
                    )
                }
                TypeSlot::FunctionReturn(_, name) => {
                    format!(
                        "  ✗ Could not determine the return type of function '{}'\n\
                         \x20   • The function body doesn't assign a known-type value to '{}'.{}\n\
                         \x20   → Add an explicit return type: FUNCTION (RE) {} ... ;",
                        name, name, reason_hint, name
                    )
                }
                TypeSlot::Argument(_, callable, arg) => {
                    format!(
                        "  ✗ Could not determine the type of argument '{}' of '{}'\n\
                         \x20   • No call site passes a value with a known type for this argument.{}\n\
                         \x20   → Add an explicit type: {} (RE)",
                        arg, callable, reason_hint, arg
                    )
                }
            };
            for line in hint.lines() {
                msg.push_str(&format!("\n│  {}", line));
            }
            msg.push_str("\n│");
        }

        msg.push_str("\n│  The type resolver builds a dependency graph and resolves");
        msg.push_str("\n│  types from leaves inward. If a slot has no path to a");
        msg.push_str("\n│  known type, or is part of a cycle, it cannot be resolved.");
        msg.push_str("\n│");
        msg.push_str("\n╰──────────────────────────────────────────────────────────");
        // Use the location of the first unresolvable slot for diagnostic placement
        let first_loc = no_info_slots
            .iter()
            .chain(cycle_slots.iter())
            .filter_map(|s| self.nodes.get(s)?.declared_at.clone())
            .next();
        Err(RosyError {
            message: msg,
            location: first_loc,
            severity: crate::errors::RosyErrorSeverity::Error,
        }
        .into())
    }

    /// Extract the human-readable reason from a resolution rule, if available.
    fn rule_reason(rule: &ResolutionRule) -> Option<&str> {
        match rule {
            ResolutionRule::InferredFrom { reason, .. } => Some(reason.as_str()),
            ResolutionRule::Mirror { reason, .. } => Some(reason.as_str()),
            _ => None,
        }
    }

    /// A self-update `A(i) := real ops on A(i)` is a real array.
    /// A self-update that produces DA/CD/VE stays an ANY cell array.
    fn real_array_self_update(
        &mut self,
        slot: &TypeSlot,
        recipe: &ExprRecipe,
        extra: usize,
    ) -> Option<RosyType> {
        let guess = RosyType::new(rosy_lib::RosyBaseType::RE, extra);
        self.nodes.get_mut(slot)?.resolved = Some(guess);
        let got = self.evaluate_recipe(recipe).ok()?;
        self.nodes.get_mut(slot)?.resolved = None;
        if got.base_type == rosy_lib::RosyBaseType::RE && got.dimensions == extra {
            Some(got)
        } else {
            None
        }
    }

    /// Cycles with no DA anchor (`source_n` copied from `new_source_n` and
    /// back) are real arrays. A cycle whose recipe is not a real stays ANY.
    fn resolve_real_cycles(&mut self, leftovers: &[TypeSlot]) {
        let mut guess: HashMap<TypeSlot, RosyType> = leftovers
            .iter()
            .map(|slot| {
                let extra = self.nodes.get(slot).map(|n| n.extra_dims).unwrap_or(0);
                (
                    slot.clone(),
                    RosyType::new(rosy_lib::RosyBaseType::RE, extra),
                )
            })
            .collect();

        for _ in 0..=leftovers.len() {
            let mut changed = false;
            for slot in leftovers {
                let extra = guess.get(slot).map(|t| t.dimensions).unwrap_or(0);
                for (s, t) in &guess {
                    if let Some(node) = self.nodes.get_mut(s) {
                        node.resolved = Some(*t);
                    }
                }
                let recipe = self.nodes.get(slot).map(|n| n.rule.clone());
                let next = match recipe {
                    Some(ResolutionRule::InferredFrom { recipe, .. }) => {
                        match self.evaluate_recipe(&recipe) {
                            Ok(t)
                                if t.base_type == rosy_lib::RosyBaseType::RE
                                    && t.dimensions == extra =>
                            {
                                RosyType::new(rosy_lib::RosyBaseType::RE, extra)
                            }
                            _ => RosyType::ANY(),
                        }
                    }
                    _ => RosyType::ANY(),
                };
                if guess.get(slot) != Some(&next) {
                    guess.insert(slot.clone(), next);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        for slot in leftovers {
            let ty = guess.get(slot).copied().unwrap_or_else(RosyType::ANY);
            let real = ty.base_type == rosy_lib::RosyBaseType::RE;
            if let Some(node) = self.nodes.get_mut(slot) {
                node.resolved = Some(ty);
                node.rule = ResolutionRule::InferredFrom {
                    recipe: ExprRecipe::Literal(ty),
                    reason: if real {
                        "real cycle".to_string()
                    } else {
                        "cycle/untyped cell defaulted to ANY".to_string()
                    },
                };
            }
        }
    }

    fn base_slot(expr: &Expr, ctx: &ScopeContext) -> Option<TypeSlot> {
        let name = match &expr.inner {
            ExprKind::Var(var) => &var.identifier.name,
            ExprKind::Ident(ident) => &ident.name,
            _ => return None,
        };
        ctx.variables.get(name).cloned()
    }

    /// A real recipe is not the whole story.
    /// `POINTS(1) := POINTS(1) & x` is a vector.
    /// `PHI := PHI % (-1)` is a DA cell.
    /// A direct `Y := PHI` follows that DA. The next copy does not,
    /// so the particle arrays stay f64.
    fn reopen_mixed_reals(&mut self) {
        self.series_from_coef_formals();
        self.keep_mixed_cells_untyped();
        let structural_da: HashSet<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.saw_da)
            .map(|(s, _)| s.clone())
            .collect();
        // One hop along a value that is still a series, like `Y := PHI`.
        // `CONS(ALPHA)` and `OUTPUT|1` do not flow, so coef lists and the
        // particle times stay real. The hop stops there, so `source_x := Y`
        // stays f64. A 0-d cell that is indexed (`M(I)`) stays ANY.
        let hop: Vec<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| {
                !n.saw_da
                    && !n.type_probed
                    && !scalar_index_blocks_da(n)
                    && n.series_flow.iter().any(|dep| structural_da.contains(dep))
            })
            .map(|(s, _)| s.clone())
            .collect();
        for slot in hop {
            if let Some(node) = self.nodes.get_mut(&slot) {
                node.saw_da = true;
            }
        }

        // ANY temps in a callee (`BX := ALPHA * ALPHA`) follow a series
        // argument for as many steps as the body is deep. Real arrays do
        // not, so the particle coordinates stay f64.
        let mut series: HashSet<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.saw_da)
            .map(|(s, _)| s.clone())
            .collect();
        loop {
            let mut grew = false;
            // A formal becomes DA only when every call passes a series.
            // `ENGE(S)` is also called as `ENGE(5)`, and `M(I)` is an array,
            // so those stay ANY.
            let mut calls: HashMap<TypeSlot, (usize, usize)> = HashMap::new();
            for (param, flows) in &self.call_arg_deps {
                let entry = calls.entry(param.clone()).or_insert((0, 0));
                entry.0 += 1;
                if flows.iter().any(|dep| series.contains(dep)) {
                    entry.1 += 1;
                }
            }
            // A whole array passed in (`CS Y` with `Y` a list of series)
            // is not one series: the formal stays an untyped cell holding
            // the array (rosy-team/rosy#123 finding 45). Only a fox formal
            // is an explicit ANY that this can retype, and a fox array's
            // rank is its declared dimension count (`VARIABLE Y 100 6`).
            let gets_array = |param: &TypeSlot| {
                self.call_arg_whole.iter().any(|(p, cell)| {
                    p == param && self.nodes.get(cell).is_some_and(|n| n.extra_dims > 0)
                })
            };
            let promote: Vec<TypeSlot> = calls
                .into_iter()
                .filter(|(param, (total, hits))| *total > 0 && hits == total && !gets_array(param))
                .map(|(param, _)| param)
                .collect();
            for param in promote {
                if let Some(node) = self.nodes.get_mut(&param)
                    && !node.saw_da
                    && !node.type_probed
                    && !scalar_index_blocks_da(node)
                {
                    node.saw_da = true;
                    series.insert(param);
                    grew = true;
                }
            }
            let more: Vec<TypeSlot> = self
                .nodes
                .iter()
                .filter(|(slot, n)| {
                    !series.contains(*slot)
                        && !n.type_probed
                        && !scalar_index_blocks_da(n)
                        && n.resolved.is_some_and(|t| t.is_any())
                        && n.series_flow.iter().any(|dep| series.contains(dep))
                })
                .map(|(s, _)| s.clone())
                .collect();
            if !more.is_empty() {
                grew = true;
                for slot in more {
                    if let Some(node) = self.nodes.get_mut(&slot) {
                        node.saw_da = true;
                    }
                    series.insert(slot);
                }
            }
            if !grew {
                break;
            }
        }

        let cd_cells = self.cells_that_can_hold_cd();
        let slots: Vec<TypeSlot> = self.nodes.keys().cloned().collect();
        for slot in slots {
            let (explicit, ty, saw_da, saw_vec, probed, indexed, recipes, holds_cd) = {
                let Some(node) = self.nodes.get(&slot) else {
                    continue;
                };
                let Some(ty) = node.resolved else { continue };
                // A cell that can also be given a CD must not be narrowed to
                // a DA: the conversion keeps only the real constant part.
                let holds_cd = cd_cells.contains(&slot);
                (
                    matches!(node.rule, ResolutionRule::Explicit(_)),
                    ty,
                    node.saw_da,
                    node.saw_vec,
                    node.type_probed,
                    node.indexed,
                    if node.saw_vec {
                        node.assign_recipes.clone()
                    } else {
                        Vec::new()
                    },
                    holds_cd,
                )
            };
            // `&` is also string glue. A literal in the recipe is enough to
            // tell those cells from `x1i := TEMP|3 ; x1i := x1i & TEMP|3`.
            let stringish = saw_vec
                && recipes
                    .iter()
                    .any(|recipe| matches!(arm_of(recipe, &slot, &self.nodes), Arm::String));
            // A fox formal is explicit ANY. A series argument replaces that.
            if explicit && !(ty.is_any() && saw_da && !probed) {
                continue;
            }
            let next = if probed {
                if ty.is_any() {
                    None
                } else {
                    Some((
                        RosyType::new(rosy_lib::RosyBaseType::ANY, ty.dimensions),
                        "TYPE() reads this cell",
                    ))
                }
            } else if saw_da
                && !saw_vec
                && holds_cd
                && !ty.is_any()
                && matches!(
                    ty.base_type,
                    rosy_lib::RosyBaseType::RE | rosy_lib::RosyBaseType::VE
                )
            {
                Some((
                    RosyType::new(rosy_lib::RosyBaseType::ANY, ty.dimensions),
                    "holds a DA or a CD",
                ))
            } else if saw_da
                && !saw_vec
                && !holds_cd
                && matches!(
                    ty.base_type,
                    rosy_lib::RosyBaseType::RE
                        | rosy_lib::RosyBaseType::VE
                        | rosy_lib::RosyBaseType::ANY
                )
            {
                Some((
                    RosyType::new(rosy_lib::RosyBaseType::DA, ty.dimensions),
                    "holds a DA",
                ))
            } else if saw_vec && indexed && !saw_da && !probed && ty.dimensions == 0 {
                // `S := 0 ; S := S&0` and then VELGET / `S#0`. One COSY cell
                // is a vector and a scalar. An indexed array (`COORD(I)`)
                // keeps its rank and can still become VE.
                Some((
                    RosyType::new(rosy_lib::RosyBaseType::ANY, ty.dimensions),
                    "indexed cell stays untyped",
                ))
            } else if saw_vec && ty.base_type == rosy_lib::RosyBaseType::RE {
                Some((
                    RosyType::new(rosy_lib::RosyBaseType::VE, ty.dimensions),
                    "built by concatenation",
                ))
            } else if saw_vec
                && !saw_da
                && !probed
                && !indexed
                && !stringish
                && ty.base_type == rosy_lib::RosyBaseType::ANY
            {
                // `x1i := TEMP|3` then `x1i := x1i & TEMP|3`. TEMP is an ANY
                // cell (PARSETEXT), so the concat resolved as ANY and every
                // later `x1i|s` cloned the whole array. The values are reals.
                Some((
                    RosyType::new(rosy_lib::RosyBaseType::VE, ty.dimensions),
                    "real concatenation",
                ))
            } else {
                None
            };
            if let Some((next_ty, reason)) = next
                && let Some(node) = self.nodes.get_mut(&slot)
            {
                node.resolved = Some(next_ty);
                node.rule = ResolutionRule::InferredFrom {
                    recipe: ExprRecipe::Literal(next_ty),
                    reason: reason.to_string(),
                };
            }
        }
        self.keep_kind_changes_untyped();
        self.refine_real_uses();
    }

    /// `NAME(recipe)`, with NAME one of CONS / INT / NINT, reads a cell
    /// whose kind it keeps (empty until types are resolved).
    fn reads_wide_cell(&self, name: &str, recipe: &ExprRecipe) -> bool {
        self.wide_kinds.borrow().kept_by(name, &value_slots(recipe))
    }

    /// `CONS(C)` of an untyped cell C was typed a real (also when C was
    /// untyped only for a while, `V := 1&2; SHOW V; W := NINT(V)`). COSY's
    /// CONS of a CM or CD is a CM, and INT / NINT of a vector are vectors,
    /// so when C can hold one of those the result keeps that kind. Fill
    /// `wide_kinds`, then untype every inferred cell assigned such a call,
    /// and its copies (rosy-team/rosy#123, final typing round).
    fn widen_kind_preserving_intrinsics(&mut self) {
        let wide = self.cells_with_wide_kinds();
        if wide.complex.is_empty() && wide.vector.is_empty() {
            return;
        }
        *self.wide_kinds.borrow_mut() = wide;
        fn has_call(recipe: &ExprRecipe, r: &TypeResolver) -> bool {
            match recipe {
                ExprRecipe::UnaryIntrinsic { name, inner } => {
                    (kind_preserving_intrinsic(name) && r.reads_wide_cell(name, inner))
                        || has_call(inner, r)
                }
                ExprRecipe::BinaryOp { left, right, .. } | ExprRecipe::Concat(left, right) => {
                    has_call(left, r) || has_call(right, r)
                }
                ExprRecipe::WithDimensions(inner, _) => has_call(inner, r),
                _ => false,
            }
        }
        let changed: Vec<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| {
                !matches!(n.rule, ResolutionRule::Explicit(_))
                    && n.resolved.is_some_and(|t| !t.is_any())
                    // `W := NINT(V)` was typed while V was still untyped;
                    // V is a vector now, so W's real type is stale too.
                    && n.assign_recipes.iter().any(|r| {
                        has_call(r, self)
                            && self
                                .evaluate_recipe(r)
                                .is_ok_and(|t| t.is_any() || Some(t) != n.resolved)
                    })
            })
            .map(|(s, _)| s.clone())
            .collect();
        for slot in &changed {
            if let Some(node) = self.nodes.get_mut(slot)
                && let Some(ty) = node.resolved
            {
                let any = RosyType::new(rosy_lib::RosyBaseType::ANY, ty.dimensions);
                node.resolved = Some(any);
                node.rule = ResolutionRule::InferredFrom {
                    recipe: ExprRecipe::Literal(any),
                    reason: "CONS/INT/NINT of a cell that can hold a CM, CD or vector".into(),
                };
            }
        }
        self.untype_copies_of(changed);
        self.sync_mirrors();
    }

    /// Cells that can hold a CM or CD, and cells that can hold a vector:
    /// typed so, or assigned a value of that kind (also through an
    /// explicitly typed cell, a call argument, a by-reference store or a
    /// function result), until nothing changes. Only what the program is
    /// known to store counts.
    fn cells_with_wide_kinds(&self) -> WideKinds {
        use rosy_lib::RosyBaseType as B;
        let mut wide = WideKinds::default();
        for (slot, node) in &self.nodes {
            match node.resolved.map(|t| t.base_type) {
                Some(B::CM | B::CD) => {
                    wide.complex.insert(slot.clone());
                }
                Some(B::VE) => {
                    wide.vector.insert(slot.clone());
                }
                _ => {}
            }
        }
        let mut writes: HashMap<TypeSlot, (bool, bool)> = HashMap::new();
        loop {
            let mut grew = false;
            let mut add = |wide: &mut WideKinds, slot: &TypeSlot, (c, v): (bool, bool)| {
                if c && wide.complex.insert(slot.clone()) {
                    grew = true;
                }
                if v && wide.vector.insert(slot.clone()) {
                    grew = true;
                }
            };
            for (slot, node) in &self.nodes {
                let mut kinds = (false, false);
                for r in node
                    .assign_recipes
                    .iter()
                    .chain(self.explicit_stores.get(slot).into_iter().flatten())
                {
                    let (c, v) = self.recipe_kinds(r, &wide);
                    kinds = (kinds.0 || c, kinds.1 || v);
                }
                for (param, flows) in &self.call_arg_deps {
                    if param == slot {
                        for f in flows {
                            kinds.0 |= wide.complex.contains(f);
                            kinds.1 |= wide.vector.contains(f);
                        }
                    }
                }
                if let ResolutionRule::Mirror { source, .. } = &node.rule {
                    kinds.0 |= wide.complex.contains(source);
                    kinds.1 |= wide.vector.contains(source);
                }
                add(&mut wide, slot, kinds);
            }
            for (formal, recipes) in &self.formal_writes {
                let mut kinds = writes.get(formal).copied().unwrap_or_default();
                for r in recipes {
                    let (c, v) = self.recipe_kinds(r, &wide);
                    kinds = (kinds.0 || c, kinds.1 || v);
                }
                writes.insert(formal.clone(), kinds);
                add(&mut wide, formal, kinds);
            }
            for (param, cell) in &self.call_arg_whole {
                if let Some(&kinds) = writes.get(param) {
                    let entry = writes.entry(cell.clone()).or_default();
                    *entry = (entry.0 || kinds.0, entry.1 || kinds.1);
                    add(&mut wide, cell, kinds);
                }
            }
            if !grew {
                break;
            }
        }
        wide
    }

    /// Whether the value of `recipe` can be a CM or CD, and whether it can
    /// be a vector, given the cells in `wide`.
    fn recipe_kinds(&self, recipe: &ExprRecipe, wide: &WideKinds) -> (bool, bool) {
        use rosy_lib::BinaryOp as Op;
        use rosy_lib::RosyBaseType as B;
        let of_type = |t: RosyType| (matches!(t.base_type, B::CM | B::CD), t.base_type == B::VE);
        // A static type adds its kind. It does not rule the others out: a
        // real typed from `CONS(D)` while D's kind was unknown, or a copy of
        // such a cell, is retyped from these sets afterwards.
        let static_kinds = self
            .evaluate_recipe(recipe)
            .map(of_type)
            .unwrap_or((false, false));
        let of_slot = |s: &TypeSlot| (wide.complex.contains(s), wide.vector.contains(s));
        let or = |a: (bool, bool), b: (bool, bool)| (a.0 || b.0, a.1 || b.1);
        let structural = match recipe {
            ExprRecipe::Literal(t) => of_type(*t),
            ExprRecipe::Variable(s) => of_slot(s),
            // An element of a vector (`source_x(P)`) is a real.
            ExprRecipe::IndexedVariable(s, n) => {
                match self.nodes.get(s).and_then(|node| node.resolved) {
                    Some(t) if t.base_type == B::VE && *n > t.dimensions => (false, false),
                    _ => of_slot(s),
                }
            }
            // `A & B` builds a vector, unless it is string glue.
            ExprRecipe::Concat(..) => {
                let glue = matches!(
                    arm_of(
                        recipe,
                        &TypeSlot::Variable(Vec::new(), String::new()),
                        &self.nodes
                    ),
                    Arm::String
                );
                (false, !glue)
            }
            // `V|I` of a vector is a real, `V|(1&N)` a vector; `Z|1` of a CD
            // is a CM.
            ExprRecipe::BinaryOp {
                op: Op::Extract,
                left,
                right,
            } => {
                let (c, v) = self.recipe_kinds(left, wide);
                (c, v && matches!(**right, ExprRecipe::Concat(..)))
            }
            ExprRecipe::BinaryOp { op, left, right } => {
                if matches!(
                    op,
                    Op::Eq | Op::Neq | Op::Lt | Op::Gt | Op::Lte | Op::Gte | Op::And | Op::Or
                ) {
                    (false, false)
                } else {
                    or(
                        self.recipe_kinds(left, wide),
                        self.recipe_kinds(right, wide),
                    )
                }
            }
            ExprRecipe::UnaryIntrinsic { name, inner } => {
                let is = |n: &str| name.eq_ignore_ascii_case(n);
                if is("CM") || is("CD") {
                    (true, false)
                } else if is("VE") {
                    (false, true)
                } else if is("CONS") {
                    (self.recipe_kinds(inner, wide).0, false)
                } else if is("INT") || is("NINT") {
                    (false, self.recipe_kinds(inner, wide).1)
                } else if real_result_intrinsic(name)
                    || ["DA", "RE", "ST", "LO"].iter().any(|n| is(n))
                {
                    (false, false)
                } else {
                    self.recipe_kinds(inner, wide)
                }
            }
            ExprRecipe::WithDimensions(inner, _) => self.recipe_kinds(inner, wide),
            ExprRecipe::Unknown(_) => (false, false),
        };
        or(static_kinds, structural)
    }

    /// Cells that can hold a CD at some point (rosy-team/rosy#123, final
    /// typing round): a cell assigned a CD value, a formal some call passes
    /// a CD-holding cell (`SHOW C` with `C := CD(1)`), a formal that stores
    /// a CD and every variable a call hands to it whole (`MK W` with
    /// `X := CD(1)*2` in MK), a function result whose result variable holds
    /// one, and so on along copies (`G1 := C`) until nothing changes. A
    /// series cell in this set is not narrowed to a DA: converting a CD to a
    /// DA keeps only its real constant part.
    fn cells_that_can_hold_cd(&self) -> HashSet<TypeSlot> {
        let mut cd: HashSet<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.resolved
                    .is_some_and(|t| t.base_type == rosy_lib::RosyBaseType::CD)
            })
            .map(|(s, _)| s.clone())
            .collect();
        // Formals whose stores reach the variable a call passes whole.
        let mut writes_cd: HashSet<TypeSlot> = HashSet::new();
        loop {
            let mut grew = false;
            for (slot, node) in &self.nodes {
                if cd.contains(slot) {
                    continue;
                }
                let assigned = node
                    .assign_recipes
                    .iter()
                    .any(|r| self.recipe_may_be_cd(r, &cd));
                let passed = self
                    .call_arg_deps
                    .iter()
                    .any(|(param, flows)| param == slot && flows.iter().any(|f| cd.contains(f)));
                let mirrored = matches!(&node.rule, ResolutionRule::Mirror { source, .. }
                    if cd.contains(source));
                if assigned || passed || mirrored {
                    cd.insert(slot.clone());
                    grew = true;
                }
            }
            for (formal, recipes) in &self.formal_writes {
                if !writes_cd.contains(formal)
                    && recipes.iter().any(|r| self.recipe_may_be_cd(r, &cd))
                {
                    writes_cd.insert(formal.clone());
                    cd.insert(formal.clone());
                    grew = true;
                }
            }
            for (param, cell) in &self.call_arg_whole {
                if writes_cd.contains(param) && !writes_cd.contains(cell) {
                    writes_cd.insert(cell.clone());
                    cd.insert(cell.clone());
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        cd
    }

    /// The value of `recipe` can be a CD, given the cells in `cd` that can
    /// hold one. A coefficient (`Z|1`), a comparison, a concatenation, `DA()`
    /// and the real-valued intrinsics (`CONS`, `ABS`, ...) are not.
    fn recipe_may_be_cd(&self, recipe: &ExprRecipe, cd: &HashSet<TypeSlot>) -> bool {
        use rosy_lib::BinaryOp as Op;
        if self
            .evaluate_recipe(recipe)
            .is_ok_and(|t| t.base_type == rosy_lib::RosyBaseType::CD)
        {
            return true;
        }
        match recipe {
            ExprRecipe::Literal(t) => t.base_type == rosy_lib::RosyBaseType::CD,
            ExprRecipe::Variable(s) | ExprRecipe::IndexedVariable(s, _) => cd.contains(s),
            ExprRecipe::BinaryOp { op, left, right } => {
                !matches!(
                    op,
                    Op::Eq
                        | Op::Neq
                        | Op::Lt
                        | Op::Gt
                        | Op::Lte
                        | Op::Gte
                        | Op::And
                        | Op::Or
                        | Op::Extract
                ) && (self.recipe_may_be_cd(left, cd) || self.recipe_may_be_cd(right, cd))
            }
            ExprRecipe::UnaryIntrinsic { name, inner } => {
                if name.eq_ignore_ascii_case("CD") {
                    true
                } else if real_result_intrinsic(name)
                    || ["DA", "RE", "CM", "ST", "LO", "VE"]
                        .iter()
                        .any(|n| name.eq_ignore_ascii_case(n))
                {
                    false
                } else {
                    self.recipe_may_be_cd(inner, cd)
                }
            }
            ExprRecipe::WithDimensions(inner, _) => self.recipe_may_be_cd(inner, cd),
            ExprRecipe::Concat(..) | ExprRecipe::Unknown(_) => false,
        }
    }

    /// `READ` stores a real when the line is a legal number and a string
    /// otherwise (COSY manual 3.5), and `READB` the kind of the record read
    /// (each COSY record carries its type), so their cell is ANY. Two
    /// exceptions keep read parameters (PHAD's `READ 77 timestepsize`,
    /// `READB 77 NT`) off the dynamic path, and `READ` into them stops on a
    /// line that is not a number instead of keeping a part of it (`READB`
    /// stops on a record that is not a real):
    /// - a `VARIABLE name 1` cell: COSY keeps only the first character of a
    ///   string there (`abc` reads as `a`), and one word holds no vector or
    ///   DA, so it is a number cell;
    /// - a cell whose value some assignment uses in arithmetic
    ///   (`H := TSTEP/2`): it must hold a real there, or COSY itself stops
    ///   with a type error.
    fn type_read_dests(&mut self) {
        let dests: Vec<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.read_dest && !matches!(n.rule, ResolutionRule::Explicit(_)))
            .map(|(s, _)| s.clone())
            .collect();
        for slot in dests {
            let numeric = self.nodes[&slot].unit_cell
                || self
                    .nodes
                    .values()
                    .any(|n| n.assign_recipes.iter().any(|r| arithmetic_use(r, &slot)));
            let node = self.nodes.get_mut(&slot).unwrap();
            if node.resolved.is_some() {
                continue;
            }
            match (&node.rule, numeric) {
                (ResolutionRule::Unresolved, true) => {
                    node.rule = ResolutionRule::InferredFrom {
                        recipe: ExprRecipe::Literal(RosyType::RE()),
                        reason: "READ dest: a number cell".to_string(),
                    };
                }
                // Another assignment types the cell (`N := 0; READ 5 N`).
                (ResolutionRule::InferredFrom { .. } | ResolutionRule::Mirror { .. }, true) => {}
                _ => {
                    node.rule = ResolutionRule::InferredFrom {
                        recipe: ExprRecipe::Literal(RosyType::ANY()),
                        reason: "READ dest: a real or a string, by the text".to_string(),
                    };
                    node.resolved = Some(RosyType::ANY());
                    node.depends_on.clear();
                    node.assign_recipes
                        .push(ExprRecipe::Literal(RosyType::ANY()));
                }
            }
        }
    }

    /// A COSY cell holds whatever was assigned last. `Y := 6; Y := DA(1);
    /// Y := 7` holds a real again, and `WRITE 6 Y` prints 7, not a one-term
    /// DA table. A DA (or vector) cell that is also assigned a real is only
    /// an approximation: it computes the same numbers, but its kind is wrong
    /// while it holds the real. That stays a static DA (PHAD's `Y(I) :=
    /// source_x(P)` before the Taylor step) unless the kind shows: the cell is
    /// printed, or `TYPE` reads it (already ANY). A store the DA or vector
    /// cannot hold at all (a string, a logical) always makes the cell ANY.
    fn keep_kind_changes_untyped(&mut self) {
        use rosy_lib::RosyBaseType as B;
        let mut untyped: Vec<TypeSlot> = Vec::new();
        for (slot, node) in &self.nodes {
            let Some(ty) = node.resolved else { continue };
            if matches!(node.rule, ResolutionRule::Explicit(_))
                || !matches!(ty.base_type, B::DA | B::CD | B::VE)
            {
                continue;
            }
            let mut approx = false;
            let mut foreign = false;
            for recipe in &node.assign_recipes {
                let Ok(t) = self.evaluate_recipe(recipe) else {
                    continue;
                };
                if t.is_any() || t.dimensions != ty.dimensions || t.base_type == ty.base_type {
                    continue;
                }
                match (ty.base_type, t.base_type) {
                    (B::DA | B::VE, B::RE) | (B::CD, B::RE | B::CM | B::DA) => approx = true,
                    _ => foreign = true,
                }
            }
            // A printed element shows the kind unless the cell is a vector
            // and every such index is a real.
            let element_shows = !node.element_reads.is_empty()
                && !(ty.base_type == B::VE
                    && node.element_reads.iter().all(|index| {
                        self.evaluate_recipe(index)
                            .is_ok_and(|t| t.base_type == B::RE && t.dimensions == 0)
                    }));
            if foreign || (approx && (node.kind_observed || element_shows)) {
                untyped.push(slot.clone());
            }
        }
        for slot in &untyped {
            if let Some(node) = self.nodes.get_mut(slot)
                && let Some(ty) = node.resolved
            {
                let any = RosyType::new(rosy_lib::RosyBaseType::ANY, ty.dimensions);
                node.resolved = Some(any);
                node.rule = ResolutionRule::InferredFrom {
                    recipe: ExprRecipe::Literal(any),
                    reason: "holds different kinds at different times".to_string(),
                };
            }
        }
        self.untype_copies_of(untyped);
    }

    /// `Y := 1.5; Z := Y; WRITE 6 Z; Y := DA(1)`: Z was typed from Y while Y
    /// was still a static DA, but in COSY Z holds whatever Y held when it
    /// was copied, here the real 1.5. Once Y is untyped, every inferred cell
    /// with an assignment computed from Y that now evaluates to ANY is
    /// untyped too, as is every argument a call passes a value of Y, and so
    /// on along chains (`W := Z`) until nothing changes (rosy-team/rosy#123
    /// finding 60).
    fn untype_copies_of(&mut self, mut changed: Vec<TypeSlot>) {
        // Every slot retyped here is ANY, so the filter below never picks
        // it again and the loop ends.
        while !changed.is_empty() {
            let next: Vec<TypeSlot> = self
                .nodes
                .iter()
                .filter(|(slot, node)| {
                    if matches!(node.rule, ResolutionRule::Explicit(_))
                        || !node.resolved.is_some_and(|t| !t.is_any())
                    {
                        return false;
                    }
                    let copies = node.assign_recipes.iter().any(|r| {
                        changed.iter().any(|c| r.references_slot(c))
                            && self.evaluate_recipe(r).is_ok_and(|t| t.is_any())
                    });
                    // An argument typed from its calls (a fox formal made a
                    // DA because every call passes a series, or an untyped
                    // Rosy-syntax formal: `SHOW Z`) holds Z's kinds once Z
                    // is untyped.
                    let passed = self.call_arg_deps.iter().any(|(param, flows)| {
                        param == *slot && flows.iter().any(|f| changed.contains(f))
                    });
                    copies || passed
                })
                .map(|(slot, _)| slot.clone())
                .collect();
            for slot in &next {
                if let Some(node) = self.nodes.get_mut(slot)
                    && let Some(ty) = node.resolved
                {
                    let any = RosyType::new(rosy_lib::RosyBaseType::ANY, ty.dimensions);
                    node.resolved = Some(any);
                    node.rule = ResolutionRule::InferredFrom {
                        recipe: ExprRecipe::Literal(any),
                        reason: "copies a cell that holds different kinds".to_string(),
                    };
                }
            }
            changed = next;
        }
    }

    /// A mirror copied its source while the source still had its first type.
    /// The reopen pass can retype that source (`POINTS` becomes a list of
    /// vectors), so copy it again. PHAD's `POLVAL ... POINTS 3 RESULT 3` kept
    /// `RESULT` as one real per entry and lost every far-field kick after
    /// the first particle in a leaf.
    fn sync_mirrors(&mut self) {
        for _ in 0..=self.nodes.len() {
            let stale: Vec<(TypeSlot, RosyType)> = self
                .nodes
                .iter()
                .filter_map(|(slot, node)| {
                    let ResolutionRule::Mirror { source, .. } = &node.rule else {
                        return None;
                    };
                    let src = self.nodes.get(source)?.resolved?;
                    (node.resolved != Some(src)).then(|| (slot.clone(), src))
                })
                .collect();
            if stale.is_empty() {
                return;
            }
            for (slot, ty) in stale {
                if let Some(node) = self.nodes.get_mut(&slot) {
                    node.resolved = Some(ty);
                }
            }
        }
    }

    /// `FUNCTION RAD SERIES; ... SERIES|0 ...` called as `RAD(OUTPUT(1),L)`:
    /// the formal is read as a Taylor constant term, so the cell handed to it
    /// holds a series. Inline, `OUTPUT(1)|0` already says so; moving that read
    /// into a helper must not turn OUTPUT into a real.
    fn series_from_coef_formals(&mut self) {
        let cells: Vec<TypeSlot> = self
            .call_arg_cells
            .iter()
            .filter(|(formal, _)| self.nodes.get(formal).is_some_and(|n| n.coef_read))
            .map(|(_, cell)| cell.clone())
            .collect();
        for cell in cells {
            if let Some(node) = self.nodes.get_mut(&cell)
                && !matches!(node.rule, ResolutionRule::Explicit(_))
                && !node.unit_cell
                && !node.type_probed
                && !scalar_index_blocks_da(node)
            {
                node.saw_da = true;
            }
        }
    }

    /// `OUTPUT(1) := SCX` after `SC_D2 DX DY DZ SCX`: SCX is ANY only because
    /// it was handed to an ANY formal, and that formal fills it with a series.
    /// Copying it out is no evidence that OUTPUT also holds a plain real.
    fn reads_any_arg_cell(&self, recipe: &ExprRecipe) -> bool {
        match recipe {
            ExprRecipe::Variable(s) | ExprRecipe::IndexedVariable(s, _) => {
                self.nodes.get(s).is_some_and(|n| n.any_arg_cell)
            }
            _ => false,
        }
    }

    /// A literal, a `VARIABLE name 1` cell, or an explicitly typed cell: it
    /// can never hold a series.
    fn always_real(&self, recipe: &ExprRecipe) -> bool {
        match recipe {
            ExprRecipe::Literal(_) => true,
            ExprRecipe::Variable(s) | ExprRecipe::IndexedVariable(s, _) => self
                .nodes
                .get(s)
                .is_some_and(|n| n.unit_cell || matches!(n.rule, ResolutionRule::Explicit(_))),
            _ => false,
        }
    }

    /// A COSY cell can hold a real on one path and a series on another:
    /// `DELTI(1) := T-(TC|I)`, or `DELTI(1) := DA(1)+T-(TC|I)`.
    /// As a DA, the real path comes back as a series, and a later `TC|I` reads
    /// a Taylor coefficient instead of a list element. Those cells stay ANY.
    /// `Y(I) := source_x(P)` is not mixed: an f64 store is only an initial value.
    fn keep_mixed_cells_untyped(&mut self) {
        let series: HashSet<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.saw_da)
            .map(|(s, _)| s.clone())
            .collect();
        let mixed: Vec<TypeSlot> = self
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.saw_da
                    && n.assign_recipes
                        .iter()
                        .any(|r| r.open_kind() == OpenKind::Da)
                    && n.assign_recipes.iter().any(|r| {
                        r.open_kind() != OpenKind::Da
                            && !matches!(r, ExprRecipe::Literal(_))
                            && !series.iter().any(|dep| r.references_slot(dep))
                            && !self.reads_any_arg_cell(r)
                            && self.evaluate_recipe(r).is_ok_and(|t| t.is_any())
                    })
            })
            .map(|(s, _)| s.clone())
            .collect();
        for slot in mixed {
            if let Some(node) = self.nodes.get_mut(&slot) {
                node.saw_da = false;
                node.series_flow.clear();
            }
        }
    }

    /// Readers of a real vector were typed ANY while the vector was still a
    /// cell (`x1 := x1i|s`, then `d_in := (cons(a)-x1)*(nxi1|s)`). Once the
    /// vector is `Vec<f64>`, those readers are plain reals. `d_in` waits
    /// until `x1` has been updated, so this repeats.
    fn refine_real_uses(&mut self) {
        let written = self.written_back_types();
        loop {
            let mut changed = false;
            let slots: Vec<TypeSlot> = self.nodes.keys().cloned().collect();
            for slot in slots {
                let Some(node) = self.nodes.get(&slot) else {
                    continue;
                };
                if node.saw_da
                    || node.type_probed
                    || node.extra_dims > 0
                    || node.assign_recipes.is_empty()
                    || matches!(node.rule, ResolutionRule::Explicit(_))
                    || !node.resolved.is_some_and(|t| t.is_any())
                {
                    continue;
                }
                let recipes = node.assign_recipes.clone();
                let mut next: Option<RosyType> = None;
                let mut keep = true;
                // `D := 1; PD D D` with `B := A + DA(1)` in PD: the call
                // stores a DA into D through the formal, so D is not a real
                // cell (rosy-team/rosy#123 finding 57).
                let stores = recipes
                    .iter()
                    .map(|r| self.evaluate_recipe(r))
                    .chain(written.get(&slot).into_iter().flatten().map(|t| Ok(*t)));
                for t in stores {
                    let Ok(t) = t else {
                        keep = false;
                        break;
                    };
                    // A VE recipe is a list (`PARTICLES := ZEROVEC`, then
                    // `EMPTY := PARTICLES` and `EMPTY#0`). Only a cell whose
                    // every store is a scalar real becomes RE.
                    if t.is_any()
                        || t.dimensions != 0
                        || !matches!(
                            t.base_type,
                            rosy_lib::RosyBaseType::RE | rosy_lib::RosyBaseType::LO
                        )
                    {
                        keep = false;
                        break;
                    }
                    next = Some(match next {
                        Some(prev) if prev == t => prev,
                        Some(_) => {
                            keep = false;
                            break;
                        }
                        None => t,
                    });
                }
                if keep
                    && let Some(next_ty) = next
                    && let Some(node) = self.nodes.get_mut(&slot)
                {
                    node.resolved = Some(next_ty);
                    node.rule = ResolutionRule::InferredFrom {
                        recipe: ExprRecipe::Literal(next_ty),
                        reason: "real uses of a real vector".to_string(),
                    };
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// What calls store into a caller's variable through a by-reference
    /// argument: for each variable passed whole (`PD D D`), the kinds the
    /// callee assigns to that formal, also through a formal it passes on to
    /// another routine (`PN A B; PD A B`). A recipe that cannot be typed
    /// counts as ANY.
    fn written_back_types(&self) -> HashMap<TypeSlot, Vec<RosyType>> {
        let mut formal: HashMap<TypeSlot, Vec<RosyType>> = HashMap::new();
        for (slot, recipes) in &self.formal_writes {
            let entry = formal.entry(slot.clone()).or_default();
            for recipe in recipes {
                let t = self
                    .evaluate_recipe(recipe)
                    .unwrap_or_else(|_| RosyType::ANY());
                if !entry.contains(&t) {
                    entry.push(t);
                }
            }
        }
        // A formal handed on to another routine's written formal is written
        // too. Repeat until no formal learns a new kind (recursion).
        loop {
            let mut grew = false;
            // A variable (not a formal) gets an entry here too; only the
            // pass below reads it, through the formal it was passed to.
            for (param, cell) in &self.call_arg_whole {
                let Some(kinds) = formal.get(param).cloned() else {
                    continue;
                };
                let entry = formal.entry(cell.clone()).or_default();
                for t in kinds {
                    if !entry.contains(&t) {
                        entry.push(t);
                        grew = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        let mut cells: HashMap<TypeSlot, Vec<RosyType>> = HashMap::new();
        for (param, cell) in &self.call_arg_whole {
            if let Some(kinds) = formal.get(param) {
                let entry = cells.entry(cell.clone()).or_default();
                for t in kinds {
                    if !entry.contains(t) {
                        entry.push(*t);
                    }
                }
            }
        }
        cells
    }

    /// Resolve a single node by evaluating its rule.
    fn resolve_node(&mut self, slot: &TypeSlot) -> Result<()> {
        let file = self
            .nodes
            .get(slot)
            .and_then(|n| n.declared_at.as_ref())
            .and_then(|l| l.file.clone());
        syntax_config::with_path(file.as_deref(), || self.resolve_node_inner(slot))
    }

    fn resolve_node_inner(&mut self, slot: &TypeSlot) -> Result<()> {
        let node = self
            .nodes
            .get(slot)
            .ok_or_else(|| anyhow!("No node for slot {}", slot))?;

        if node.resolved.is_some() {
            return Ok(());
        }

        let rule = node.rule.clone();
        let declared_at = node.declared_at.clone();
        let assigned_at = node.assigned_at.clone();
        let resolved_type = match rule {
            ResolutionRule::Explicit(t) => t,
            ResolutionRule::InferredFrom { recipe, reason } => {
                let self_referential = recipe.references_slot(slot);
                match self.evaluate_recipe(&recipe) {
                    Ok(t) => t,
                    Err(_) if self_referential && syntax_config::is_cosy_syntax() => {
                        let extra = self.nodes.get(slot).map(|n| n.extra_dims).unwrap_or(0);
                        if extra > 0 {
                            // `A(I) := 2*A(I)+1` is a real array.
                            // `SSL(I) := SSL(I) + DA(...)` stays a cell array.
                            self.real_array_self_update(slot, &recipe, extra)
                                .unwrap_or_else(|| {
                                    RosyType::new(rosy_lib::RosyBaseType::ANY, extra)
                                })
                        } else {
                            RosyType::RE()
                        }
                    }
                    Err(e) => {
                        let hint = if self_referential {
                            "\n\n\thint: this variable's type depends on itself — use an explicit type cast (e.g. VE(8))"
                        } else {
                            ""
                        };
                        let msg = format!("while resolving {}: {}\n\t({}){hint}", slot, e, reason);
                        let loc = assigned_at.clone().or_else(|| declared_at.clone());
                        return Err(anyhow::Error::from(RosyError {
                            message: msg,
                            location: loc,
                            severity: crate::errors::RosyErrorSeverity::Error,
                        }));
                    }
                }
            }
            ResolutionRule::Mirror { source, .. } => self
                .nodes
                .get(&source)
                .and_then(|n| n.resolved)
                .ok_or_else(|| {
                    anyhow!(
                        "Mirror source {} not resolved when resolving {}",
                        source,
                        slot
                    )
                })?,
            ResolutionRule::Unresolved => {
                if syntax_config::is_cosy_syntax() {
                    RosyType::ANY()
                } else {
                    let msg = format!(
                        "No type could be determined for {}\n  💡 Add an explicit type annotation or assign a value with a known type.",
                        slot
                    );
                    return Err(RosyError {
                        message: msg,
                        location: node.declared_at.clone(),
                        severity: crate::errors::RosyErrorSeverity::Error,
                    }
                    .into());
                }
            }
        };

        self.nodes.get_mut(slot).unwrap().resolved = Some(resolved_type);
        Ok(())
    }

    /// Evaluate an ExprRecipe using already-resolved slot types.
    pub fn evaluate_recipe(&self, recipe: &ExprRecipe) -> Result<RosyType> {
        match recipe {
            ExprRecipe::Literal(t) => Ok(*t),
            ExprRecipe::Variable(slot) => self
                .nodes
                .get(slot)
                .and_then(|n| n.resolved)
                .ok_or_else(|| anyhow!("Variable slot {} not resolved", slot)),
            ExprRecipe::IndexedVariable(slot, num_indices) => {
                let base = self
                    .nodes
                    .get(slot)
                    .and_then(|n| n.resolved)
                    .ok_or_else(|| anyhow!("Variable slot {} not resolved", slot))?;
                if base.is_any() {
                    return Ok(RosyType::ANY());
                }
                // Cascade: peel min(indices, dimensions), then if remaining
                // index applies to a (VE) (dim=0 VE base), it extracts to RE.
                // Mirrors VariableIdentifier::type_of's cascade exactly.
                let mut remaining = *num_indices;
                let dim_peel = remaining.min(base.dimensions);
                let new_dim = base.dimensions - dim_peel;
                remaining -= dim_peel;
                if remaining == 1 && new_dim == 0 && base.base_type == rosy_lib::RosyBaseType::VE {
                    return Ok(RosyType::RE());
                }
                if remaining > 0 {
                    return Err(anyhow!(
                        "IndexedVariable: too many indices ({} for {} dims)",
                        num_indices,
                        base.dimensions
                    ));
                }
                Ok(RosyType::new(base.base_type, new_dim))
            }
            ExprRecipe::WithDimensions(inner, extra_dims) => {
                let mut t = self.evaluate_recipe(inner)?;
                t.dimensions += extra_dims;
                Ok(t)
            }
            ExprRecipe::BinaryOp { op, left, right } => {
                let left_type = self.evaluate_recipe(left)?;
                let right_type = self.evaluate_recipe(right)?;
                // `PHI(1) := PHI(1)%(-1)` while PHI(1) still holds a real: the
                // runtime gives a DA (COSY), but here that stays a cell with
                // DA evidence (open_kind), so the one-hop rule in
                // reopen_mixed_reals decides how far the series spreads. A
                // static DA would flow through every copy (`OUTB := Y`) and
                // turn real particle arrays into series. Only an operand that
                // can never hold a series (`2%(-1)`, `VARIABLE C 1`) gives a
                // static DA here.
                if *op == rosy_lib::BinaryOp::Derive
                    && left_type == RosyType::RE()
                    && !self.always_real(left)
                {
                    return Err(anyhow!("derive of a cell that holds a real for now"));
                }
                let result = op.return_type(&left_type, &right_type);
                result.ok_or_else(|| {
                    anyhow!(
                        "No operator rule for {:?}({}, {})",
                        op,
                        left_type,
                        right_type
                    )
                })
            }
            ExprRecipe::Concat(left, right) => {
                let left_type = self.evaluate_recipe(left)?;
                let right_type = self.evaluate_recipe(right)?;
                rosy_lib::BinaryOp::Concat
                    .return_type(&left_type, &right_type)
                    .ok_or_else(|| anyhow!("No concat rule for {} & {}", left_type, right_type))
            }
            ExprRecipe::UnaryIntrinsic { name, inner } => {
                let input_type = self.evaluate_recipe(inner)?;
                if input_type.is_any()
                    && kind_preserving_intrinsic(name)
                    && self.reads_wide_cell(name, inner)
                {
                    return Ok(RosyType::ANY());
                }
                rosy_lib::unary_return_type(name, &input_type)
                    .ok_or_else(|| anyhow!("No {name} rule for {}", input_type))
            }
            ExprRecipe::Unknown(reason) => {
                let detail = reason
                    .as_deref()
                    .unwrap_or("expression type could not be determined statically");
                Err(anyhow!("{}", detail))
            }
        }
    }

    // ─── Phase 3: Apply Resolved Types ──────────────────────────────────

    /// Walk the AST and fill in all `None` type fields with resolved types.
    pub fn apply_to_ast(
        &self,
        statements: &mut [Statement],
        current_scope: &[String],
    ) -> Result<()> {
        for stmt in statements.iter_mut() {
            if let Some(result) = stmt.inner.hydrate_resolved_types(self, current_scope) {
                result?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod array_of_series_formal_tests {
    //! A procedure argument that every call gives a series becomes a series
    //! (DA); one that a call gives a whole array of series holds the array
    //! and stays an untyped cell (rosy-team/rosy#123 finding 45).
    use super::*;
    use crate::ast;
    use crate::program::{IncludeTracker, Program, syntax_config};
    use std::path::Path;

    fn resolve(src: &str, file: &str) -> TypeResolver {
        syntax_config::with_path(Some(Path::new(file)), || {
            let program = ast::parse_source(src).unwrap().next().expect("program");
            let mut ast = Program::from_rule_with_includes(
                program,
                Some(Path::new(file)),
                &mut IncludeTracker::default(),
            )
            .unwrap()
            .expect("ast");
            TypeResolver::resolve(&mut ast).unwrap().0
        })
    }

    fn arg_type(resolver: &TypeResolver, proc: &str, arg: &str) -> RosyType {
        resolver
            .nodes
            .iter()
            .find_map(|(slot, node)| match slot {
                TypeSlot::Argument(_, p, a) if p == proc && a == arg => node.resolved,
                _ => None,
            })
            .unwrap_or_else(|| panic!("no type for {proc} {arg}"))
    }

    /// One procedure, two arguments: a list of series (declared array) and
    /// a single series. Each argument is judged by its own call value.
    #[test]
    fn a_list_of_series_stays_untyped_a_series_becomes_da() {
        let r = resolve(
            "BEGIN;
PROCEDURE RUN;
    VARIABLE NM 1; VARIABLE K 1; VARIABLE Y 100 6; VARIABLE S 100;
    PROCEDURE P YY SS; WRITE 6 YY SS; ENDPROCEDURE;
    DAINI 2 1 0 NM;
    LOOP K 1 6; Y(K) := K+DA(1); ENDLOOP;
    S := 2+DA(1);
    P Y S;
ENDPROCEDURE;
RUN;
END;
",
            "t.fox",
        );
        assert_eq!(arg_type(&r, "P", "YY"), RosyType::ANY());
        assert_eq!(arg_type(&r, "P", "SS"), RosyType::DA());
    }

    fn var_type(resolver: &TypeResolver, name: &str) -> RosyType {
        resolver
            .nodes
            .iter()
            .find_map(|(slot, node)| match slot {
                TypeSlot::Variable(_, n) if n == name => node.resolved,
                _ => None,
            })
            .unwrap_or_else(|| panic!("no type for {name}"))
    }

    /// `READB` stores the record's kind (rosy-team/rosy#123 finding 2): a
    /// cell only READB writes is ANY, also one that held a real before;
    /// a one-word cell and a cell used in arithmetic stay real (PHAD's
    /// `READB 77 NT`), like READ dests; an explicit type is kept.
    #[test]
    fn readb_dests_take_the_record_kind() {
        let r = resolve(
            "BEGIN;
PROCEDURE RUN;
    VARIABLE W 10; VARIABLE Z 10; VARIABLE ONE 1; VARIABLE H 10; VARIABLE B 10;
    Z := 5;
    OPENFB 23 'x.bin' 'OLD';
    READB 23 W; READB 23 Z; READB 23 ONE; READB 23 H; READB 23 B;
    CLOSEF 23;
    B := H/2;
    WRITE 6 W Z ONE B;
ENDPROCEDURE;
RUN;
END;
",
            "t.fox",
        );
        assert_eq!(var_type(&r, "W"), RosyType::ANY());
        assert_eq!(var_type(&r, "Z"), RosyType::ANY());
        assert_eq!(var_type(&r, "ONE"), RosyType::RE());
        assert_eq!(var_type(&r, "H"), RosyType::RE());
        let r = resolve(
            "BEGIN;
    VARIABLE (VE) V;
    OPENFB 23 'x.bin' 'OLD';
    READB 23 V;
    WRITE 6 V;
END;
",
            "t.rosy",
        );
        assert_eq!(var_type(&r, "V"), RosyType::VE());
    }

    /// The control: an element of the list is one series.
    #[test]
    fn an_element_of_a_list_of_series_becomes_da() {
        let r = resolve(
            "BEGIN;
PROCEDURE RUN;
    VARIABLE NM 1; VARIABLE K 1; VARIABLE Y 100 6;
    PROCEDURE P YY; WRITE 6 YY; ENDPROCEDURE;
    DAINI 2 1 0 NM;
    LOOP K 1 6; Y(K) := K+DA(1); ENDLOOP;
    P Y(2);
ENDPROCEDURE;
RUN;
END;
",
            "t.fox",
        );
        assert_eq!(arg_type(&r, "P", "YY"), RosyType::DA());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn loc() -> SourceLocation {
        SourceLocation {
            line: 1,
            col: 1,
            snippet: String::new(),
            file: None,
        }
    }

    /// A store of kind `ty` (READS, LTRUE, ...) into a cell that is already
    /// resolved to `resolved` when the store is wired. In a COSY program
    /// that is a cell stamped earlier; the resolver only gets there with
    /// ANY today, so the other kinds are checked on the function directly.
    fn store_into(resolved: RosyType, ty: RosyType, path: &str) -> RosyType {
        syntax_config::with_path(Some(Path::new(path)), || {
            let mut resolver = TypeResolver::new();
            let slot = TypeSlot::Variable(vec![], "X".to_string());
            resolver.insert_slot(slot.clone(), None, None);
            resolver.nodes.get_mut(&slot).unwrap().resolved = Some(resolved);
            let mut ctx = ScopeContext::default();
            ctx.variables.insert("X".to_string(), slot.clone());
            resolver.note_dest_store("X", 0, ty, "test store", &ctx, loc());
            resolver.nodes[&slot].resolved.unwrap()
        })
    }

    #[test]
    fn dest_store_into_an_already_resolved_cell() {
        // COSY: a real cell that also gets a string is ANY.
        assert_eq!(
            store_into(RosyType::RE(), RosyType::ST(), "t.fox"),
            RosyType::ANY()
        );
        // The same kind again changes nothing.
        assert_eq!(
            store_into(RosyType::ST(), RosyType::ST(), "t.fox"),
            RosyType::ST()
        );
        // An ANY cell stays ANY.
        assert_eq!(
            store_into(RosyType::ANY(), RosyType::LO(), "t.fox"),
            RosyType::ANY()
        );
        // Rosy syntax has no fallback to ANY: the declared kind stays and
        // the transpiler reports the mismatch.
        assert_eq!(
            store_into(RosyType::RE(), RosyType::ST(), "t.rosy"),
            RosyType::RE()
        );
    }

    /// The pass retypes only inferred DA, CD and VE cells. An explicit type
    /// is never replaced, even with a real store and a WRITE of the cell.
    #[test]
    fn kind_changes_leave_explicit_cells_alone() {
        let mut resolver = TypeResolver::new();
        let explicit = TypeSlot::Variable(vec![], "E".to_string());
        let inferred = TypeSlot::Variable(vec![], "I".to_string());
        let quiet = TypeSlot::Variable(vec![], "Q".to_string());
        resolver.insert_slot(explicit.clone(), Some(&RosyType::DA()), None);
        for slot in [&inferred, &quiet] {
            resolver.insert_slot(slot.clone(), None, None);
            resolver.nodes.get_mut(slot).unwrap().resolved = Some(RosyType::DA());
        }
        for slot in [&explicit, &inferred, &quiet] {
            let node = resolver.nodes.get_mut(slot).unwrap();
            node.assign_recipes
                .push(ExprRecipe::Literal(RosyType::RE()));
            node.assign_recipes
                .push(ExprRecipe::Literal(RosyType::DA()));
            node.kind_observed = slot != &quiet;
        }
        resolver.keep_kind_changes_untyped();
        assert_eq!(resolver.nodes[&explicit].resolved, Some(RosyType::DA()));
        assert_eq!(resolver.nodes[&inferred].resolved, Some(RosyType::ANY()));
        assert_eq!(resolver.nodes[&quiet].resolved, Some(RosyType::DA()));
    }
}

#[cfg(test)]
mod copies_and_write_back_tests {
    //! Cells that copy a cell whose kind changes (rosy-team/rosy#123
    //! finding 60), and variables a callee writes through an argument
    //! (finding 57). The construct cases check the printed values; these
    //! check that the fixes leave the common cells statically typed.
    use super::*;
    use crate::ast;
    use crate::program::{IncludeTracker, Program, syntax_config};
    use std::path::Path;

    fn types(src: &str) -> HashMap<String, RosyType> {
        types_in(src, "t.fox")
    }

    /// Global variables by name, arguments as `PROC.ARG`.
    fn types_in(src: &str, file: &str) -> HashMap<String, RosyType> {
        syntax_config::with_path(Some(Path::new(file)), || {
            let program = ast::parse_source(src).unwrap().next().expect("program");
            let mut ast = Program::from_rule_with_includes(
                program,
                Some(Path::new(file)),
                &mut IncludeTracker::default(),
            )
            .unwrap()
            .expect("ast");
            let resolver = TypeResolver::resolve(&mut ast).unwrap().0;
            resolver
                .nodes
                .iter()
                .filter_map(|(slot, node)| match slot {
                    TypeSlot::Variable(scope, name) if scope.is_empty() => {
                        Some((name.clone(), node.resolved?))
                    }
                    TypeSlot::Argument(_, callable, arg) => {
                        Some((format!("{callable}.{arg}"), node.resolved?))
                    }
                    _ => None,
                })
                .collect()
        })
    }

    #[test]
    fn copies_of_a_kind_changing_cell_are_untyped_others_stay_typed() {
        let t = types(
            "BEGIN;
VARIABLE N 1; VARIABLE Y 100; VARIABLE Z 100; VARIABLE W 100;
VARIABLE S 100; VARIABLE T 100; VARIABLE D 100; VARIABLE E 100;
DAINI 2 1 0 N;
Y := 1.5; Z := Y; W := Z; S := 1.5; T := S; D := DA(1); E := D;
WRITE 6 Z W T E;
Y := DA(1); WRITE 6 Y;
END;
",
        );
        assert_eq!(t["Y"], RosyType::ANY());
        assert_eq!(t["Z"], RosyType::ANY());
        assert_eq!(t["W"], RosyType::ANY());
        // Controls: a real copied from a real, a DA copied from a DA.
        assert_eq!(t["T"], RosyType::RE());
        assert_eq!(t["E"], RosyType::DA());
    }

    /// Only cells that take Y's value are untyped: `CONS(Y)` reads Y but is
    /// always a real, so `CONS(Y)+DA(1)` is always a DA; a procedure argument
    /// given an unrelated series stays a DA, and the real copy T stays RE
    /// although calls are around.
    #[test]
    fn untyping_follows_only_values_of_the_kind_changing_cell() {
        let t = types(
            "BEGIN;
VARIABLE N 1; VARIABLE Y 100; VARIABLE Z 100; VARIABLE C 100;
VARIABLE S 100; VARIABLE T 100; VARIABLE Q 100; VARIABLE CD 100;
PROCEDURE SHOW X; WRITE 6 X; ENDPROCEDURE;
PROCEDURE P2 X2; WRITE 6 X2; ENDPROCEDURE;
DAINI 2 1 0 N;
Y := 1.5; Z := Y; C := CONS(Y); CD := CONS(Y)+DA(1); S := 1.5; T := S;
Q := 2+DA(1); SHOW Z; P2 Q; WRITE 6 Z C CD T Q;
Y := DA(1); WRITE 6 Y;
END;
",
        );
        assert_eq!(t["Z"], RosyType::ANY());
        assert_eq!(t["SHOW.X"], RosyType::ANY());
        assert_eq!(t["C"], RosyType::RE());
        assert_eq!(t["CD"], RosyType::DA());
        assert_eq!(t["T"], RosyType::RE());
        assert_eq!(t["Q"], RosyType::DA());
        assert_eq!(t["P2.X2"], RosyType::DA());
    }

    /// A Rosy-syntax argument declared `(DA)` keeps its declared type even
    /// when a call passes it a copy of a kind-changing cell.
    #[test]
    fn untyping_leaves_declared_arguments_alone() {
        let t = types_in(
            "BEGIN;
    VARIABLE Y;
    VARIABLE Z;
    VARIABLE (RE) NM;
    PROCEDURE SHOW X (DA);
        WRITE 6 X;
    ENDPROCEDURE;
    DAINI 2 1 0 NM;
    Y := 1.5;
    Z := Y;
    SHOW Z;
    WRITE 6 Z;
    Y := DA(1);
    WRITE 6 Y;
END;
",
            "t.rosy",
        );
        assert_eq!(t["Z"], RosyType::ANY());
        assert_eq!(t["SHOW.X"], RosyType::DA());
    }

    #[test]
    fn cons_int_nint_keep_the_kind_only_of_wide_cells() {
        let t = types(
            "BEGIN;
VARIABLE N 1; VARIABLE C 100; VARIABLE V 100; VARIABLE A 100; VARIABLE S 100 3;
VARIABLE X 100; VARIABLE W 100; VARIABLE U 100; VARIABLE Q 100; VARIABLE E 100;
VARIABLE K 1; VARIABLE T 1;
PROCEDURE SHOW X; WRITE 6 X; ENDPROCEDURE;
DAINI 2 2 0 N;
C := CM(1&2); SHOW C; V := 1&2; T := TYPE(V); A := DA(1); SHOW A;
LOOP K 1 3; S(K) := K; ENDLOOP;
X := CONS(C); W := NINT(V); U := CONS(A); Q := CONS(V); E := NINT(V|1);
WRITE 6 X W U Q E;
END;
",
        );
        // CONS of a CM cell is a CM, NINT of a vector cell a vector (V is
        // untyped: TYPE reads it).
        assert_eq!(t["V"], RosyType::ANY());
        assert_eq!(t["X"], RosyType::ANY());
        assert_eq!(t["W"], RosyType::ANY());
        // Controls: CONS of a DA, CONS of a vector (COSY: a real), NINT of
        // one element of the vector.
        assert_eq!(t["U"], RosyType::RE());
        assert_eq!(t["Q"], RosyType::RE());
        assert_eq!(t["E"], RosyType::RE());
    }

    #[test]
    fn a_cell_that_can_hold_a_cd_is_not_narrowed_to_da() {
        let t = types(
            "BEGIN;
VARIABLE N 1; VARIABLE Z 100; VARIABLE C 100; VARIABLE G1 100; VARIABLE R 100;
VARIABLE W 100; VARIABLE S 100;
PROCEDURE PKC G K; WRITE 6 G|K; ENDPROCEDURE;
PROCEDURE PDA G K; WRITE 6 G|K; ENDPROCEDURE;
PROCEDURE PG; G1 := C; ENDPROCEDURE;
PROCEDURE SHOW X; WRITE 6 X; ENDPROCEDURE;
PROCEDURE MK X; X := CD(1)*2; ENDPROCEDURE;
PROCEDURE PR X; X := CONS(C) + DA(1); ENDPROCEDURE;
DAINI 2 2 0 N;
Z := 3*CD(1); PKC Z 1; C := CD(1); SHOW C; PG; R := DA(1); PDA R 1;
W := DA(1); MK W; S := DA(1); PR S;
WRITE 6 G1 W S;
END;
",
        );
        // Given a CD: stays an untyped cell (DA would drop the CD).
        assert_eq!(t["PKC.G"], RosyType::ANY());
        assert_eq!(t["SHOW.X"], RosyType::ANY());
        assert_eq!(t["C"], RosyType::ANY());
        assert_eq!(t["G1"], RosyType::ANY());
        assert_eq!(t["W"], RosyType::ANY());
        assert_eq!(t["MK.X"], RosyType::ANY());
        // Controls: only DAs (CONS of a CD is a real, so PR stores a DA).
        assert_eq!(t["PDA.G"], RosyType::DA());
        assert_eq!(t["R"], RosyType::DA());
        assert_eq!(t["S"], RosyType::DA());
    }

    #[test]
    fn a_callee_store_widens_only_when_it_is_not_a_real() {
        let t = types(
            "BEGIN;
VARIABLE N 1; VARIABLE D 100; VARIABLE E 100; VARIABLE F 100; VARIABLE H 100;
VARIABLE M 100;
PROCEDURE PD A B; B := A + DA(1); ENDPROCEDURE;
PROCEDURE P0 A B; B := 5; ENDPROCEDURE;
PROCEDURE PN A B; PD A B; ENDPROCEDURE;
DAINI 2 1 0 N;
D := 1; PD D D; F := 1; P0 F F; H := 1; PN H H; E := 1; PD E M;
WRITE 6 D F H E;
END;
",
        );
        assert_eq!(t["D"], RosyType::ANY());
        assert_eq!(t["H"], RosyType::ANY());
        // A callee that stores a real, and a variable only read by PD.
        assert_eq!(t["F"], RosyType::RE());
        assert_eq!(t["E"], RosyType::RE());
    }
}
