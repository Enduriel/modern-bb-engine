//! The `_code` object a transpiler gets: one function's code, which the transpiler
//! changes through its methods. Once the transpiler returns, the object is spent and
//! every method throws.

use squirrel::bytecode::{Constant, FunctionProto};
use squirrel::{ClassBuilder, SQVM, SqArray, SqClass, SqStrongRef, SqTable};

/// The payload of a `_code` object.
pub(crate) struct CodeObject {
	/// `None` once the transpiler has returned.
	proto: Option<FunctionProto>,
	script: String,
	function: String,
}

impl CodeObject {
	pub(crate) fn new(proto: FunctionProto, script: &str, function: &str) -> Self {
		CodeObject { proto: Some(proto), script: script.to_string(), function: function.to_string() }
	}

	/// The code as the transpiler left it; the object is spent after.
	pub(crate) fn finish(&mut self) -> Option<FunctionProto> {
		self.proto.take()
	}

	fn proto(&mut self) -> Result<&mut FunctionProto, String> {
		self.proto.as_mut().ok_or_else(|| {
			format!("the code of \"{}\" in \"{}\" was already loaded: a transpiler can only change it before it returns", self.function, self.script)
		})
	}

	fn literal_index(&mut self, index: i64) -> Result<usize, String> {
		let count = self.proto()?.literals.len();
		usize::try_from(index)
			.ok()
			.filter(|&i| i < count)
			.ok_or_else(|| format!("no literal {index}: the function has {count} (0 to {})", count as i64 - 1))
	}
}

/// Build the `_code` class. It is no global: scripts only ever get instances.
pub(crate) fn build_class(vm: &mut SQVM) -> SqClass<CodeObject> {
	const NAME: &str = "ModernEngine.Code";
	let class = ClassBuilder::<CodeObject>::new(NAME)
		.method("getScript", |c: &mut CodeObject| c.script.clone())
		.method("getFunction", |c: &mut CodeObject| c.function.clone())
		.method("getLiterals", |c: &mut CodeObject, vm: &SQVM| -> Result<SqStrongRef, String> {
			let mut array = SqArray::new(vm);
			for literal in &c.proto()?.literals {
				array.push(literal.clone());
			}
			Ok(array.to_strong())
		})
		.method("getLiteral", |c: &mut CodeObject, index: i64| -> Result<Constant, String> {
			let i = c.literal_index(index)?;
			Ok(c.proto()?.literals[i].clone())
		})
		.method("setLiteral", |c: &mut CodeObject, index: i64, value: Constant| -> Result<(), String> {
			let i = c.literal_index(index)?;
			c.proto()?.literals[i] = value;
			Ok(())
		})
		.method("findLiteral", |c: &mut CodeObject, value: Constant| -> Result<i64, String> {
			let (script, function) = (c.script.clone(), c.function.clone());
			c.proto()?
				.literals
				.iter()
				.position(|l| *l == value)
				.map(|i| i as i64)
				.ok_or_else(|| format!("no literal {value} in \"{function}\" in \"{script}\""))
		})
		.build(vm);
	SqTable::root(vm).remove(NAME);
	class
}
