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

pub mod constant;
pub mod path;
pub mod proto;
mod stream;
#[cfg(test)]
mod tests;

pub use constant::Constant;
pub use path::{FunctionEntry, FunctionPath, PathError, Segment, list_functions};
pub use proto::{FunctionProto, LineInfo, LocalVarInfo, OuterValue, RawInstruction};
pub use stream::{DecodeError, decode, encode};
