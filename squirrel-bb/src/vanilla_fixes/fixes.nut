// The engine's fixes of bugs in the game's own scripts (see vanilla_fixes/mod.rs). It
// leaves `::__bb_vanilla_fixes`, an array of tables, one per fix:
//   id               what the log and the settings call it;
//   script, func     the function it changes (transpiler targets);
//   bug(_code)       where in the function's code the bug is: an array of places, empty
//                    when it isn't there;
//   fixed(_code)     whether the code already reads as the fix would leave it (the game
//                    fixed it, or a mod's own copy of the script did);
//   apply(_code, _at) the change, at the places `bug` found.
// The engine wraps each in a transpiler that applies it when `bug` finds the bug, and
// otherwise skips, saying whether the function is already fixed or has changed so the
// fix no longer recognises it.

local Op = ::ModernEngine.Transpiler.Op;

// The instruction numbers of the calls of the method `_name` (their PrepCallKs).
local calls = @(_code, _name) _code.findAll(Op.PrepCallK, { callee = _name });

// The instruction that last writes register `_reg` before instruction `_before`, as
// { at, instr }; null when no single one does (see lastWriteOf).
local function source( _code, _reg, _before )
{
	local w = _code.lastWriteOf(_reg, _before);
	return w == null ? null : { at = w, instr = _code.get(w) };
}

// The constant a load last put in `_reg` before `_before` (Load, DLoad, LoadInt,
// LoadBool), as { value }; null when it isn't one.
local function constant( _code, _reg, _before )
{
	local s = source(_code, _reg, _before);
	if (s == null)
		return null;
	local i = s.instr;
	if (i.op == Op.Load)
		return { value = i.literal };
	if (i.op == Op.DLoad)
		return { value = _code.getLiteral(i.c == _reg ? i.d : i.b) };
	if (i.op == Op.LoadInt)
		return { value = i.b };
	if (i.op == Op.LoadBool)
		return { value = i.b != 0 };
	return null;
}

local function is_constant( _code, _reg, _before, _value )
{
	local c = constant(_code, _reg, _before);
	return c != null && typeof c.value == typeof _value && c.value == _value;
}

// A zero, written 0 or 0.0.
local function is_zero( _code, _reg, _before )
{
	local c = constant(_code, _reg, _before);
	return c != null && (typeof c.value == "integer" || typeof c.value == "float") && c.value == 0;
}

// The register of the parameter or local `_name` alive at `_at`, or null.
local function register_of( _code, _name, _at )
{
	try
	{
		return _code.registerOf(_name, _at);
	}
	catch (e)
	{
		return null;
	}
}

// Whether `_reg` holds the parameter `_name` before `_before`, as the call passed it.
local function is_param( _code, _reg, _before, _name )
{
	return _reg == register_of(_code, _name, 0) && _code.lastWriteOf(_reg, _before) == null;
}

// Whether `_reg` holds `this` or the root table before `_before`.
local function is_this_or_root( _code, _reg, _before )
{
	if (_reg == 0)
		return _code.lastWriteOf(0, _before) == null;
	local s = source(_code, _reg, _before);
	return s != null && s.instr.op == Op.LoadRoot;
}

// The lookup of a constant key that last writes `_reg` before `_before` (a GetK, or a
// Get whose key a load wrote), as { at, object, key }: the instruction, the object's
// register and the key; null when something else does.
local function member( _code, _reg, _before )
{
	local s = source(_code, _reg, _before);
	if (s == null)
		return null;
	local i = s.instr;
	if (i.op == Op.GetK)
		return { at = s.at, object = i.c, key = i.literal };
	if (i.op != Op.Get)
		return null;
	local key = constant(_code, i.c, s.at);
	return key == null ? null : { at = s.at, object = i.b, key = key.value };
}

// Whether `_reg` holds `<this or root>.<_key>` before `_before` (`this.Math`, `::Math`).
local function is_global( _code, _reg, _before, _key )
{
	local g = member(_code, _reg, _before);
	return g != null && g.key == _key && is_this_or_root(_code, g.object, g.at);
}

// Whether `_reg` holds `this.m.<_field>` before `_before`.
local function is_field( _code, _reg, _before, _field )
{
	local f = member(_code, _reg, _before);
	return f != null && f.key == _field && is_global(_code, f.object, f.at, "m");
}

// The binary arithmetic `_op` that last writes `_reg` before `_before`, as { at, left,
// right } (its operand registers); null when something else does.
local function arith( _code, _reg, _before, _op )
{
	local s = source(_code, _reg, _before);
	if (s == null || s.instr.op != _op)
		return null;
	// The VM computes c <op> b.
	return { at = s.at, left = s.instr.c, right = s.instr.b };
}

// The call prepared at `_prep` (a PrepCallK), if it is a method of the object
// `<this or root>.<_object>`: its callInfo; else null.
local function call_on( _code, _prep, _object )
{
	local info = _code.callInfo(_prep);
	return is_global(_code, _code.get(_prep).c, _prep, _object) ? info : null;
}

// The calls of Math's `_name` (their PrepCallKs) whose arguments `_args(_code, _info)`
// accepts.
local function math_calls( _code, _name, _args )
{
	return calls(_code, _name).filter(function( _i, _prep ) {
		local info = call_on(_code, _prep, "Math");
		return info != null && _args(_code, info);
	});
}

// A fix that renames `_count` calls of Math's `_from` to `_to`, each with arguments
// `_args` accepts: the bug is those calls and none of `_to` that read the same way;
// already fixed, the reverse. Other calls of either are left alone.
local function rename( _id, _script, _function, _from, _to, _count, _args )
{
	return {
		id = _id,
		script = _script,
		func = _function,
		bug = function( _code )
		{
			local at = math_calls(_code, _from, _args);
			return at.len() == _count && math_calls(_code, _to, _args).len() == 0 ? at : [];
		},
		fixed = @(_code) math_calls(_code, _from, _args).len() == 0 && math_calls(_code, _to, _args).len() == _count,
		apply = function( _code, _at )
		{
			local m = _code.matcher();
			while (m.tryFind(Op.PrepCallK, { callee = _from }) != null)
				if (_at.find(m.pos()) != null)
					m.renameCall(_to);
		},
	};
}

// max(0, this.m.<_field> + <the parameter _param>), the zero written either way, the
// sum either way round.
local function zero_and_field_plus( _field, _param )
{
	return function( _code, _info )
	{
		if (_info.args.len() != 2 || !is_zero(_code, _info.args[0], _info.call))
			return false;
		local sum = arith(_code, _info.args[1], _info.call, Op.Add);
		if (sum == null)
			return false;
		foreach (pair in [[sum.left, sum.right], [sum.right, sum.left]])
			if (is_field(_code, pair[0], sum.at, _field) && is_param(_code, pair[1], sum.at, _param))
				return true;
		return false;
	};
}

// max(0, _in.readF32()).
local function zero_and_read_f32( _code, _info )
{
	if (_info.args.len() != 2 || !is_zero(_code, _info.args[0], _info.call))
		return false;
	local s = source(_code, _info.args[1], _info.call);
	if (s == null || s.instr.op != Op.Call)
		return false;
	local read = _code.callInfo(s.at);
	if (read.name != "readF32" || read.args.len() != 0 || read.load == null)
		return false;
	local prep = _code.get(read.load);
	return prep.op == Op.PrepCallK && is_param(_code, prep.c, read.load, "_in");
}

// max(0, 1.0 - <anything> - relief), relief a local.
local function zero_and_one_less_relief( _code, _info )
{
	if (_info.args.len() != 2 || !is_zero(_code, _info.args[0], _info.call))
		return false;
	local outer = arith(_code, _info.args[1], _info.call, Op.Sub);
	if (outer == null || outer.right != register_of(_code, "relief", outer.at))
		return false;
	local inner = arith(_code, outer.left, outer.at, Op.Sub);
	return inner != null && is_constant(_code, inner.left, inner.at, 1.0);
}

// abs(1.0 - <anything> * armorPriority), armorPriority a local.
local function one_less_armor_priority( _code, _info )
{
	if (_info.args.len() != 1)
		return false;
	local diff = arith(_code, _info.args[0], _info.call, Op.Sub);
	if (diff == null || !is_constant(_code, diff.left, diff.at, 1.0))
		return false;
	local product = arith(_code, diff.right, diff.at, Op.Mul);
	local priority = product == null ? null : register_of(_code, "armorPriority", product.at);
	return priority != null && (product.left == priority || product.right == priority);
}

// For a call of spawnDetail with four arguments (brush, flags, mirrored, fadeIn): the
// instructions that last write the three after the brush, in that order, before the
// call, and their opcodes; null when the call doesn't read that way.
local function detail_writes( _code, _prep )
{
	local info = _code.callInfo(_prep);
	if (info.args.len() != 4)
		return null;
	local at = [];
	foreach (k in [1, 2, 3])
	{
		local w = _code.lastWriteOf(info.args[k], info.call);
		if (w == null || (at.len() != 0 && w <= at.top()))
			return null;
		at.push(w);
	}
	return { args = info.args, at = at, ops = at.map(@(_w) _code.get(_w).op) };
}

// Whether the instruction at `_at` is `Math.rand(0, 1) == 0` (either way round).
local function is_coin( _code, _at )
{
	local eq = _code.get(_at);
	if (eq.op != Op.Eq)
		return false;
	// Its d set: b is a literal's index, not a register.
	local zero = @(_b) eq.d != 0 ? typeof _code.getLiteral(_b) == "integer" && _code.getLiteral(_b) == 0 : is_zero(_code, _b, _at);
	foreach (pair in eq.d != 0 ? [[eq.c, eq.b]] : [[eq.b, eq.c], [eq.c, eq.b]])
	{
		local s = source(_code, pair[0], _at);
		if (s == null || s.instr.op != Op.Call || !zero(pair[1]))
			continue;
		local rand = _code.callInfo(s.at);
		if (rand.name == "rand" && rand.load != null && call_on(_code, rand.load, "Math") != null && rand.args.len() == 2
			&& is_constant(_code, rand.args[0], rand.call, 0) && is_constant(_code, rand.args[1], rand.call, 1))
			return true;
	}
	return false;
}

// The calls of spawnDetail whose three arguments after the brush are, in order, written
// by `_ops`, and are the coin flip, `false` and `0` in the positions `_coin`, `_false`
// and `_zero` (0, 1, 2 for flags, mirrored, fadeIn).
local function detail_calls_reading( _code, _ops, _coin, _false, _zero )
{
	local found = [];
	foreach (prep in calls(_code, "spawnDetail"))
	{
		local w = detail_writes(_code, prep);
		if (w == null || w.ops[0] != _ops[0] || w.ops[1] != _ops[1] || w.ops[2] != _ops[2])
			continue;
		local call = _code.callInfo(prep).call;
		if (is_coin(_code, w.at[_coin]) && is_constant(_code, w.args[1 + _false], call, false) && is_constant(_code, w.args[1 + _zero], call, 0))
			found.push(w);
	}
	return found;
}

// For each call of `_out.writeI32` whose argument is the settlement's
// `this.m.ShopSeed` or `this.m.RosterSeed`: the instruction that last writes the
// argument, and the argument's register.
local function seed_writes( _code )
{
	local found = [];
	foreach (prep in calls(_code, "writeI32"))
	{
		local info = _code.callInfo(prep);
		if (info.args.len() != 1 || !is_param(_code, _code.get(prep).c, prep, "_out"))
			continue;
		local w = _code.lastWriteOf(info.args[0], info.call);
		if (w == null)
			continue;
		local instr = _code.get(w);
		local seed = is_field(_code, info.args[0], info.call, "ShopSeed") || is_field(_code, info.args[0], info.call, "RosterSeed");
		found.push({ write = w, register = info.args[0], op = instr.op, seed = seed, call = info.call });
	}
	return found;
}

::__bb_vanilla_fixes <- [
	// actor.spawnBloodDecals calls spawnDetail(decal, Math.rand(0, 1) == 0, false, 0): its
	// arguments rotated, the random mirror flag in the flags, mirroring always off. It
	// means spawnDetail(decal, 0, Math.rand(0, 1) == 0, false). The three instructions
	// that fill the arguments write to the right ones instead; each writes after the last
	// read of its new register.
	{
		id = "blood_decal_arguments",
		script = "scripts/entity/tactical/actor",
		func = "spawnBloodDecals",
		bug = @(_code) detail_calls_reading(_code, [Op.Eq, Op.LoadBool, Op.LoadInt], 0, 1, 2),
		fixed = @(_code) detail_calls_reading(_code, [Op.Eq, Op.LoadBool, Op.LoadInt], 0, 1, 2).len() == 0
			&& detail_calls_reading(_code, [Op.LoadInt, Op.Eq, Op.LoadBool], 1, 2, 0).len() != 0,
		apply = function( _code, _at )
		{
			foreach (w in _at)
			{
				_code.set(w.at[0], { a = w.args[2] });   // rand(0, 1) == 0: mirrored
				_code.set(w.at[1], { a = w.args[3] });   // false: fadeIn
				_code.set(w.at[2], { a = w.args[1] });   // 0: the flags
			}
		},
	},

	// behavior.queryTargetValue scores a target's armour with Math.abs(1.0 - armor / 500.0
	// * armorPriority): the integer abs, so the fraction is 0 and the AI's armour
	// priority barely acts. Math.absf.
	rename("ai_armor_priority", "scripts/ai/tactical/behavior", "queryTargetValue", "abs", "absf", 1, one_less_armor_priority),

	// ai_attack_thresh.getBestTarget's penalty for an ally in the arc is
	// Math.max(0, 1.0 - 0.1 - relief): at most 0.9, so always 0. Math.maxf.
	rename("thresh_ally_penalty", "scripts/ai/tactical/behaviors/ai_attack_thresh", "getBestTarget", "max", "maxf", 1, zero_and_one_less_relief),

	// minf(100.0, max(0.0, x)): the integer max drops a relation's decayed fraction on
	// every change, and moral reputation's the same way. Math.maxf.
	rename("relation_fraction", "scripts/factions/faction", "addPlayerRelationEx", "max", "maxf", 1, zero_and_field_plus("PlayerRelation", "_r")),
	rename("moral_reputation_fraction", "scripts/states/world/asset_manager", "addMoralReputation", "max", "maxf", 1, zero_and_field_plus("MoralReputation", "_f")),

	// asset_manager.onDeserialize reads the ammo, armour parts and medicine as F32s and
	// truncates them with Math.max(0, …): every load drops their fractions. Math.maxf.
	rename("stocks_fraction_on_load", "scripts/states/world/asset_manager", "onDeserialize", "max", "maxf", 3, zero_and_read_f32),

	// settlement.onSerialize writes the float ShopSeed and RosterSeed with writeI32, through
	// an f32: past 2^24 their low bits are lost and a reloaded town rolls another shop and
	// roster. Each is made an integer first.
	{
		id = "town_seeds_whole",
		script = "scripts/entity/world/settlement",
		func = "onSerialize",
		bug = function( _code )
		{
			local seeds = seed_writes(_code).filter(@(_i, _s) _s.seed);
			return seeds.len() == 2 ? seeds : [];
		},
		// Each seed already goes through a call (`tointeger()`) on its way to writeI32.
		fixed = function( _code )
		{
			local seeds = seed_writes(_code);
			return seeds.filter(@(_i, _s) _s.seed).len() == 0 && seeds.filter(@(_i, _s) _s.op == Op.Call).len() >= 2;
		},
		apply = function( _code, _at )
		{
			// Last first: an insertion moves the instructions after it.
			_at.sort(@(_a, _b) _b.write <=> _a.write);
			foreach (s in _at)
				_code.insertAfter(s.write, _code.callHook(@(_v) _v.tointeger(), [s.register], s.register));
		},
	},
];
