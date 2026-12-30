#![forbid(unsafe_code)]
pub mod codegen;
mod dominance;
pub mod parser;
mod poison;
#[derive(Debug, Clone)]
pub struct Module {
    pub writable: Vec<Vec<u8>>,
    pub globals: Vec<Vec<u8>>,
    pub functions: Vec<Function>,
}
#[derive(Debug, Clone)]
pub struct Function {
    /// Lowered guest-only variadic body. The last argument is an internal frame pointer.
    pub variadic: bool,
    pub name: String,
    pub args: Vec<u32>,
    pub ret: u32,
    pub regs: usize,
    pub blocks: Vec<Vec<Inst>>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Val {
    Reg(usize),
    Imm(u64),
    Poison,
}
/// An invoke may only enter a defined function with the checked signature.
#[derive(Debug, Clone)]
pub enum InvokeTarget {
    Local(usize),
    Callback(Val, Vec<usize>),
}

#[derive(Debug, Clone)]
pub enum Inst {
    Nop,
    Guard(Val),
    Freeze(usize, Val),
    Unreachable,
    Fma(usize, u32, Val, Val, Val),
    Unary(usize, String, u32, Val),
    Copy(Val, Val, Val, bool),
    Fill(Val, Val, Val),
    Bin(usize, String, u32, Val, Val),
    Cmp(usize, String, u32, Val, Val),
    Cast(usize, String, u32, Val, u32),
    Select(usize, Val, Val, Val),
    Phi(usize, Vec<(usize, Val)>),
    Malloc(usize, Val),
    Calloc(usize, Val, Val),
    Realloc(usize, Val, Val),
    Free(Val),
    Alloca(usize, usize),
    StackArray(usize, usize, Val),
    StackSave(usize),
    StackRestore(Val),
    Load(usize, u32, Val),
    Store(u32, Val, Val),
    Gep(usize, Val, usize, u32, Val),
    Call(Option<usize>, usize, Vec<Val>),
    /// A local call with distinct normal and exceptional successors.
    Invoke(Option<usize>, InvokeTarget, Vec<Val>, usize, usize),
    /// Associate a scalar descriptor and expected byte count with a new payload.
    ExceptionTag(Val, u8, u8),
    Strtod(usize, Val, Val),
    NumberLiteral(usize, Val, String),
    NumberIo(usize, &'static str, Val, Val),
    FormatPath(usize, &'static str, Val, Val, Val),
    CatchValue(usize, Val),
    /// Object, selector, accepted type mask and fallback selector.
    Landing(usize, usize, u16, Option<u8>),
    /// Start or resume unwinding with a guest exception object.
    Raise(Val),
    /// Throw directly into the current frame's unwind successor.
    RaiseTo(Val, usize, usize),
    Indirect(Option<usize>, Val, Vec<usize>, Vec<Val>),
    Br(usize),
    Cond(Val, usize, usize),
    Ret(Option<Val>),
}
#[cfg(test)]
mod float_tests;
pub mod interpreter;
pub mod opt;
#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod properties;
mod runtime;

#[cfg(test)]
mod global_tests;
#[cfg(test)]
mod heap_tests;

// Function IDs occupy a separate range between data constants and writable globals.
pub(crate) fn function_token(id: usize) -> u64 {
    (0xb000_0000u64 + id as u64) << 32
}
