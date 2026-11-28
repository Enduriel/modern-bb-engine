//! Naming a function inside a script's code.
//!
//! A script's code is a tree: its top-level body, the functions declared in it, the
//! functions declared in those, and so on. Only that nesting is in the code; the
//! table, class or local a function is stored in is not, so it is no part of a path.
//!
//! A path is the names from the top-level body down, joined by `.`:
//! - `"onUse"`: the function `onUse` declared in the script's body (a class method
//!   in the table passed to `inherit`, or a function at the top level);
//! - `"onUse.inner"`: `inner`, declared inside `onUse`;
//! - `"bar#1"`: the second function named `bar` under the same parent (counted from
//!   0 in source order), when there are several;
//! - `"onUse.#0"`: the first anonymous function (`function () {}`, `@() …`) in `onUse`;
//! - `""`: the script's top-level body itself.
//!
//! A function's name is the one in its declaration: `function bar()` in a table, a
//! class or as a `local function` is `bar`; `function a::b::c()` is `c`. `x = function () {}`
//! is anonymous.

use std::fmt;

use super::FunctionProto;

/// One step of a [`FunctionPath`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
	/// The function named `name`; `index` picks one of several with that name.
	Named { name: String, index: Option<usize> },
	/// The `index`th anonymous function.
	Anonymous { index: usize },
}

impl fmt::Display for Segment {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Segment::Named { name, index: None } => f.write_str(name),
			Segment::Named { name, index: Some(i) } => write!(f, "{name}#{i}"),
			Segment::Anonymous { index } => write!(f, "#{index}"),
		}
	}
}

/// A function inside a script, from its top-level body down (see the module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionPath(pub Vec<Segment>);

impl FunctionPath {
	/// Parse `"onUse.#0"`, `"bar#1"`, or `""` for the top-level body.
	pub fn parse(text: &str) -> Result<Self, PathError> {
		if text.is_empty() {
			return Ok(FunctionPath(Vec::new()));
		}
		let syntax = |why: &str| PathError::Syntax { path: text.to_string(), message: why.to_string() };
		let segments = text
			.split('.')
			.map(|part| {
				let (name, index) = match part.split_once('#') {
					Some((name, index)) => {
						let index = index.parse::<usize>().map_err(|_| syntax(&format!("`{part}`: a number must follow `#`")))?;
						(name, Some(index))
					}
					None => (part, None),
				};
				if name.is_empty() {
					return index
						.map(|index| Segment::Anonymous { index })
						.ok_or_else(|| syntax("an empty name (two dots, or a dot at an end)"));
				}
				if !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) || name.starts_with(|c: char| c.is_ascii_digit()) {
					return Err(syntax(&format!("`{name}` is not a function name")));
				}
				Ok(Segment::Named { name: name.to_string(), index })
			})
			.collect::<Result<_, _>>()?;
		Ok(FunctionPath(segments))
	}

	/// The function this path names in `root` (a script's top-level body).
	pub fn resolve<'a>(&self, root: &'a FunctionProto) -> Result<&'a FunctionProto, PathError> {
		let indices = self.indices(root)?;
		Ok(indices.iter().fold(root, |f, &i| &f.functions[i]))
	}

	/// [`resolve`](Self::resolve), for changing the function.
	pub fn resolve_mut<'a>(&self, root: &'a mut FunctionProto) -> Result<&'a mut FunctionProto, PathError> {
		let indices = self.indices(root)?;
		Ok(indices.iter().fold(root, |f, &i| &mut f.functions[i]))
	}

	/// The index into each level's `functions` the path takes.
	pub fn indices(&self, root: &FunctionProto) -> Result<Vec<usize>, PathError> {
		let mut at = root;
		let mut out = Vec::with_capacity(self.0.len());
		for (depth, segment) in self.0.iter().enumerate() {
			let matching: Vec<usize> = at
				.functions
				.iter()
				.enumerate()
				.filter(|(_, f)| match segment {
					Segment::Named { name, .. } => f.name.as_text().is_some_and(|n| n == name.as_str()),
					Segment::Anonymous { .. } => f.name_text().is_none(),
				})
				.map(|(i, _)| i)
				.collect();
			let parent = FunctionPath(self.0[..depth].to_vec());
			let index = match segment {
				Segment::Named { index: None, .. } if matching.len() > 1 => {
					return Err(PathError::Ambiguous {
						path: self.to_string(),
						candidates: list_children(at, &parent).into_iter().filter(|e| matching.contains(&e.index)).collect(),
					});
				}
				Segment::Named { index, .. } => index.unwrap_or(0),
				Segment::Anonymous { index } => *index,
			};
			let Some(&i) = matching.get(index) else {
				return Err(PathError::NotFound {
					path: self.to_string(),
					missing: segment.to_string(),
					parent: parent.to_string(),
					candidates: list_children(at, &parent),
				});
			};
			out.push(i);
			at = &at.functions[i];
		}
		Ok(out)
	}

	/// A path one level below this one.
	pub fn child(&self, segment: Segment) -> Self {
		let mut segments = self.0.clone();
		segments.push(segment);
		FunctionPath(segments)
	}
}

impl fmt::Display for FunctionPath {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		for (i, segment) in self.0.iter().enumerate() {
			if i > 0 {
				f.write_str(".")?;
			}
			write!(f, "{segment}")?;
		}
		Ok(())
	}
}

/// A function found by [`list_functions`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionEntry {
	/// The path that names it, as [`FunctionPath::parse`] reads it.
	pub path: String,
	/// Its declared name, or `None` when anonymous.
	pub name: Option<String>,
	/// The source line it starts on (0 without line information).
	pub line: i64,
	/// Its parameters' names, `this` first.
	pub params: Vec<String>,
	/// Its index in its parent's `functions`.
	pub index: usize,
}

/// The functions directly inside `parent` (at path `parent_path`), in source order,
/// each with the shortest path that names it: its plain name when no sibling shares
/// it, else `name#N`; `#N` when anonymous.
fn list_children(parent: &FunctionProto, parent_path: &FunctionPath) -> Vec<FunctionEntry> {
	let mut seen: Vec<(Option<String>, usize)> = Vec::new();
	parent
		.functions
		.iter()
		.enumerate()
		.map(|(index, f)| {
			let name = f.name_text();
			let nth = match seen.iter_mut().find(|(n, _)| *n == name) {
				Some((_, count)) => {
					*count += 1;
					*count - 1
				}
				None => {
					seen.push((name.clone(), 1));
					0
				}
			};
			let shared = parent.functions.iter().filter(|g| g.name_text() == name).count() > 1;
			let segment = match &name {
				Some(n) => Segment::Named { name: n.clone(), index: shared.then_some(nth) },
				None => Segment::Anonymous { index: nth },
			};
			FunctionEntry {
				path: parent_path.child(segment).to_string(),
				name,
				line: f.first_line(),
				params: f.parameters.iter().map(|p| p.as_text().map(|t| t.into_owned()).unwrap_or_default()).collect(),
				index,
			}
		})
		.collect()
}

/// Every function in a script's code (`root`, its top-level body, not included),
/// depth first in source order: each function, then those inside it.
pub fn list_functions(root: &FunctionProto) -> Vec<FunctionEntry> {
	fn walk(f: &FunctionProto, path: &FunctionPath, out: &mut Vec<FunctionEntry>) {
		for entry in list_children(f, path) {
			let child = &f.functions[entry.index];
			let child_path = FunctionPath::parse(&entry.path).expect("a listed path parses");
			out.push(entry);
			walk(child, &child_path, out);
		}
	}
	let mut out = Vec::new();
	walk(root, &FunctionPath(Vec::new()), &mut out);
	out
}

/// Why a path named no single function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathError {
	Syntax { path: String, message: String },
	/// No function `missing` under `parent`; `candidates` are the ones there are.
	NotFound { path: String, missing: String, parent: String, candidates: Vec<FunctionEntry> },
	/// Several functions have the name; `candidates` are them, each with its `#N` path.
	Ambiguous { path: String, candidates: Vec<FunctionEntry> },
}

fn write_candidates(f: &mut fmt::Formatter<'_>, candidates: &[FunctionEntry]) -> fmt::Result {
	for c in candidates {
		write!(f, "\n  {} (line {}; {})", c.path, c.line, c.params.join(", "))?;
	}
	Ok(())
}

impl fmt::Display for PathError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			PathError::Syntax { path, message } => write!(f, "bad function path \"{path}\": {message}"),
			PathError::NotFound { path, missing, parent, candidates } => {
				let parent = if parent.is_empty() { "the script's body".to_string() } else { format!("\"{parent}\"") };
				write!(f, "no function \"{path}\": {parent} has no function \"{missing}\"")?;
				if candidates.is_empty() {
					write!(f, "; it declares no functions")
				} else {
					write!(f, "; it has:")?;
					write_candidates(f, candidates)
				}
			}
			PathError::Ambiguous { path, candidates } => {
				write!(f, "function path \"{path}\" names {} functions; pick one with #N:", candidates.len())?;
				write_candidates(f, candidates)
			}
		}
	}
}

impl std::error::Error for PathError {}
