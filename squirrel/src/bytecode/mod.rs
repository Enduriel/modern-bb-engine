//! A compiled script's code as data: the closure stream `sq_writeclosure` writes and
//! `sq_readclosure` reads (this VM's format), decoded into a tree of
//! [`FunctionProto`]s that can be changed and encoded back.
//!
//! This is what transpiler hooks work on: the engine decodes a script's code before it
//! loads, a transpiler rewrites one of its functions, and the result is encoded and
//! loaded in place of the original. Nothing here touches a VM: it is plain data, and
//! [`encode`] of what [`decode`] read gives back the same bytes.
//!
//! - [`constant`]: the values the stream can hold (literals, names, parameters).
//! - [`proto`]: one function's code, as the VM keeps it.
//! - [`stream`]: reading and writing the stream.
//! - [`path`]: naming a function inside a script (`"onUse.#0"`) and listing them.
//! - [`op`], [`operands`]: the opcodes, and what each instruction's operands mean.
//! - [`code`]: a function's instructions as an editable list, jumps as references.
//! - [`calls`]: what writes a register, and a call's parts.
//! - [`disasm`]: code as text.
//! - [`verify`]: checking code before the VM runs it.

pub mod calls;
pub mod code;
pub mod constant;
pub mod disasm;
pub mod op;
pub mod operands;
pub mod path;
pub mod proto;
mod stream;
pub mod verify;
#[cfg(test)]
mod calls_tests;
#[cfg(test)]
mod tests;

pub use calls::Call;
pub use code::{Code, CodeError, Instr, InstrId};
pub use constant::Constant;
pub use op::Op;
pub use path::{FunctionEntry, FunctionPath, PathError, Segment, list_functions};
pub use proto::{FunctionProto, LineInfo, LocalVarInfo, OuterValue, RawInstruction};
pub use stream::{DecodeError, decode, encode};
pub use verify::{VerifyError, verify, verify_tree};
