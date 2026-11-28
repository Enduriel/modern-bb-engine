use super::*;
use crate::SQVM;

/// `source` compiled by the VM, as the stream `write_closure` gives.
fn compiled(vm: &SQVM, source: &str) -> Vec<u8> {
	vm.compile(source, "scripts/test.nut").expect("compiles").write_closure(vm).expect("writes")
}

const CLASS_SCRIPT: &str = r#"
	this.slash <- this.inherit("scripts/skills/skill", {
		m = { Chance = 0.25, Name = "Slash" },
		function create() {
			this.m.Chance = 0.25;
		}
		function onUse( _user, _targetTile ) {
			local helper = { function bar() { return 1; } };
			local f = function ( _a ) { return _a * 2; };
			local g = @( _b ) _b + 1;
			function bar() { return 2; }
			return f(helper.bar()) + g(bar());
		}
		function onUse2() {}
	});
"#;

#[test]
fn decode_then_encode_gives_back_the_same_bytes() {
	let vm = SQVM::new(1024);
	for source in [CLASS_SCRIPT, "return 1;", "local a = [1, 2.5, true, null, \"x\"]; foreach (v in a) {} function gen() { yield 1; } function va(...) { return vargv.len(); }"] {
		let bytes = compiled(&vm, source);
		let proto = decode(&bytes).expect("decodes");
		assert_eq!(encode(&proto), bytes);
	}
}

#[test]
fn decodes_names_literals_and_nesting() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	assert_eq!(main.name, Constant::string("main"));
	assert_eq!(main.source_name, Constant::string("scripts/test.nut"));
	let names: Vec<_> = main.functions.iter().map(|f| f.name_text()).collect();
	assert_eq!(names, [Some("create".into()), Some("onUse".into()), Some("onUse2".into())]);
	assert!(main.literals.contains(&Constant::Float(0.25)));
	let on_use = &main.functions[1];
	assert_eq!(on_use.parameters, [Constant::string("this"), Constant::string("_user"), Constant::string("_targetTile")]);
	// The `bar` in the local table and the local `bar`, then the two anonymous ones,
	// in source order.
	let inner: Vec<_> = on_use.functions.iter().map(|f| f.name_text()).collect();
	assert_eq!(inner, [Some("bar".into()), None, None, Some("bar".into())]);
}

#[test]
fn paths_resolve_by_name_index_and_anonymous_index() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let at = |path: &str| FunctionPath::parse(path).and_then(|p| p.resolve(&main).map(|f| f.parameters.clone()));
	assert_eq!(at("create").unwrap(), [Constant::string("this")]);
	assert_eq!(at("onUse.#0").unwrap()[1], Constant::string("_a"));
	assert_eq!(at("onUse.#1").unwrap()[1], Constant::string("_b"));
	assert_eq!(FunctionPath::parse("").unwrap().resolve(&main).unwrap().name, Constant::string("main"));
	// `bar#1` is the local function, the second `bar` in source order.
	let line = |path: &str| FunctionPath::parse(path).unwrap().resolve(&main).unwrap().first_line();
	assert_eq!((line("onUse.bar#0"), line("onUse.bar#1")), (8, 11));
}

#[test]
fn an_ambiguous_path_lists_the_candidates() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let err = FunctionPath::parse("onUse.bar").unwrap().resolve(&main).unwrap_err();
	let PathError::Ambiguous { candidates, .. } = &err else { panic!("{err}") };
	let paths: Vec<_> = candidates.iter().map(|c| c.path.as_str()).collect();
	assert_eq!(paths, ["onUse.bar#0", "onUse.bar#1"]);
	assert!(err.to_string().contains("onUse.bar#1 (line"), "{err}");
}

#[test]
fn a_missing_path_names_what_is_there() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let err = FunctionPath::parse("onUse.nothing").unwrap().resolve(&main).unwrap_err();
	let message = err.to_string();
	assert!(message.contains("\"onUse\" has no function \"nothing\""), "{message}");
	assert!(message.contains("onUse.#0 (line"), "{message}");
	assert!(matches!(FunctionPath::parse("onUse.#5").unwrap().resolve(&main), Err(PathError::NotFound { .. })));
	assert!(matches!(FunctionPath::parse("create#1").unwrap().resolve(&main), Err(PathError::NotFound { .. })));
}

#[test]
fn bad_path_syntax_is_an_error() {
	for bad in ["a..b", ".a", "a.", "a#", "a#x", "1a", "a/b", "a-b"] {
		assert!(matches!(FunctionPath::parse(bad), Err(PathError::Syntax { .. })), "{bad}");
	}
}

#[test]
fn listing_gives_every_function_with_a_path_that_resolves_to_it() {
	let vm = SQVM::new(1024);
	let main = decode(&compiled(&vm, CLASS_SCRIPT)).unwrap();
	let list = list_functions(&main);
	let paths: Vec<_> = list.iter().map(|e| e.path.as_str()).collect();
	assert_eq!(paths, ["create", "onUse", "onUse.bar#0", "onUse.#0", "onUse.#1", "onUse.bar#1", "onUse2"]);
	assert_eq!(list[1].params, ["this", "_user", "_targetTile"]);
	assert_eq!(list[1].line, 7);
	for entry in &list {
		let f = FunctionPath::parse(&entry.path).unwrap().resolve(&main).unwrap();
		assert_eq!(f.first_line(), entry.line, "{}", entry.path);
	}
}

#[test]
fn corrupt_streams_are_errors_not_panics() {
	let vm = SQVM::new(1024);
	let bytes = compiled(&vm, CLASS_SCRIPT);
	for cut in [0, 1, 2, 10, bytes.len() / 2, bytes.len() - 1] {
		assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
	}
	let mut extra = bytes.clone();
	extra.push(0);
	assert!(decode(&extra).is_err());
	// Every single-byte flip either decodes or is an error; none panics.
	for i in 0..bytes.len() {
		let mut flipped = bytes.clone();
		flipped[i] ^= 0xFF;
		let _ = decode(&flipped);
	}
}

#[test]
fn an_encoded_stream_loads_and_runs_with_a_changed_literal() {
	let vm = SQVM::new(1024);
	let mut main = decode(&compiled(&vm, "return 0.25 * 4;")).unwrap();
	let slot = main.literals.iter().position(|c| *c == Constant::Float(0.25)).unwrap();
	main.literals[slot] = Constant::Float(0.5);
	let closure = vm.load_closure(&encode(&main)).unwrap();
	assert_eq!(closure.call_ret::<f64, _>(&vm, ()).unwrap(), Some(2.0));
}
