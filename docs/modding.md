# Modding Battle Brothers on the modern engine

The modern engine runs the game's scripts and mods as the original does: the same
`scripts/`, the same `!mods_preload`, Modern Hooks, mod_hooks and MSU. What it adds is
reached through one root table, `ModernEngine`, which only this engine defines. A later
release only adds to this page; each section names the release that added it.

## Requiring the modern engine, or checking for it (0.4.0)

The engine registers itself with Modern Hooks as a mod, `mod_modern_engine` ("Modern
Engine"), at its release version (`0.4.0`, the version `bb --version` prints). A mod
requires it, or checks for it, as it would any other mod.

A mod that only works on the modern engine requires it:

```squirrel
local mod = ::Hooks.register("mod_my_mod", "1.0.0", "My Mod");
mod.require("mod_modern_engine >= 0.4.0");
```

In the original game nothing registers `mod_modern_engine`, so Modern Hooks shows its
usual popup when the game starts: the mod requires Modern Engine, which is missing. On
an older release of the modern engine, the popup says the engine is outdated. Releases
before 0.4.0 don't register themselves, so `0.4.0` is the lowest version worth
requiring.

A mod that works in both games, and uses something from this page when it can, checks
the version first. Modern Hooks compares versions as semantic versions, so never compare
the version strings yourself. In Squirrel:

```squirrel
if (::Hooks.hasMod("mod_modern_engine") && ::Hooks.getMod("mod_modern_engine").getVersion() >= ::Hooks.SQClass.ModVersion("0.4.0"))
{
	// The modern engine, 0.4.0 or later.
}
```

In the UI's JavaScript (Modern Hooks 0.7.0 or later), anywhere in a file added with
`::Hooks.registerJS` or `registerLateJS`, its first line included:

```js
if (Hooks.hasModVersion("mod_modern_engine", ">= 0.4.0"))
{
	// The modern engine, 0.4.0 or later.
}
```

The engine registers during `!mods_preload`, before Modern Hooks checks the mods'
requirements. It registers with Modern Hooks only: a mod that uses mod_hooks alone
(without Modern Hooks) or no hook framework can still tell the engine apart, though not
its version, by the `ModernEngine` table in Squirrel and `window.ModernEngine` in the UI
(defined before any of the game's or mods' scripts run):

```squirrel
if ("ModernEngine" in ::getroottable())
{
	// The modern engine is running.
}
```

```js
if (typeof window.ModernEngine === 'object')
{
	// The modern engine is running.
}
```

Releases 0.2.0 and 0.3.0 had `ModernEngine.Version` (an integer API version, `3` and `4`)
instead; it is gone since 0.4.0. A mod that read it should check `mod_modern_engine`'s
version as above: everything below that says 0.2.0 or 0.3.0 is in those releases.

## Which copy of a file is used

When several places have the same file, the modern engine uses the copy the original
uses (checked against the original game):

1. a loose file in the game's `data/` folder (e.g. `data/scripts/x.nut`);
2. otherwise the last archive in `data/` that has it. Every `.zip` there loads, sorted
   in with the game's own `data_*.dat` by file name, character by character, capitals
   first: `mod_b.zip` beats `mod_a.zip`, and a zip named before `data_` (`aaa.zip`, or any
   name starting with a capital, like `Better Tooltips.zip`) loads before the game's own
   archives and loses to them.

The original also looks for loose files in the install folder (the one holding
`data/`), after the archives. The modern engine doesn't: put files in `data/`.

A script exists as source (`x.nut`) or compiled (`x.cnut`). Each is found as above, and
then **the newer one is loaded**, by the time stored in the archive; if both have the
same time, the `.cnut`. So a mod's `scripts/…/x.nut` only replaces the game's compiled
`x.cnut` if the mod's file is newer than the game's (dated 2025 or 2026). In the original
an older one is silently ignored; the modern engine ignores it too, but says so in the
log.

At start, `log.html` lists likely conflicts as warnings, one per pair:
`"mod_b.zip" overrides 2 files of "mod_a.zip": ui/main.html, …`. A file several mods
ship in identical copies is not a conflict, and a mod replacing the game's own files is
not reported (that's what mods do), except when the game's copy wins as above:
`"data_001.dat" (the game's own) overrides 1 file of "mod_a.zip": scripts/x.nut (its
.cnut is as new or newer)`.

## Fonts for text in any language (`registerFont`, 0.2.0)

Vanilla draws the map's text (settlement and party names, region names) with bitmap
fonts that only have the 256 characters of Windows-1252. The modern engine draws text
those fonts can't from outline fonts: the game's own TTF for that font (Cinzel), then
the system's fonts. A mod can put its own font first, for example a serif Han font for
a Chinese translation, so the names keep the game's style. The same font also covers
the UI's text in those fonts' families (see "On the UI" below):

```squirrel
// scripts/!mods_preload/mod_my_translation.nut
if ("ModernEngine" in ::getroottable())
{
	::ModernEngine.registerFont("gfx/mod_my_translation/MySerifSC-Bold.otf", {
		For = ["cinzel_bold_20", "cinzel_bold_100"],
		Scripts = "Han"
	});
}
```

`::ModernEngine.registerFont(path [, options])`:

- `path`: the font file in the game's files, as any file a mod ships (in its zip, e.g.
  under `gfx/<your mod>/`). TrueType (`.ttf`), OpenType (`.otf`) and collections
  (`.ttc`, the first font) are read.
- `options`, left out or a table (not `null`); every member is optional:
  - `For`: the vanilla font, or an array of them, this font stands in for; or `"*"`
    (the default) for all of them. Either a bitmap font of the map: `"cinzel_bold_20"`
    (settlement, party and location names), `"cinzel_bold_100"` (region names) or
    `"cinzel_20"`; each also names its typeface's family on the UI (`"Cinzel-Bold"`
    for both bold ones, `"Cinzel-Regular"`). Or a font family of the UI's
    `ui/fonts.css`, for the UI only: `"Cinzel-Regular"`, `"Cinzel-Bold"`,
    `"Arsenal-Regular"`, `"Arsenal-Italic"`, `"FreeUniversal-Regular"` (most of the
    UI's text) or `"FreeUniversal-Italic"`.
  - `Scripts`: the Unicode script, or an array of them, it's for, by their Unicode
    name: `"Han"`, `"Hiragana"`, `"Katakana"`, `"Hangul"`, `"Cyrillic"`, `"Greek"`,
    `"Arabic"`, `"Hebrew"`, `"Thai"`, `"Devanagari"`, …. Every script by default.
  - `Priority`: an integer, `0` by default. A higher priority is tried first; at the
    same priority, the font registered later is, so mods override each other in load
    order, as hooks do.
- It returns the font's family name. It throws (with the reason in the log) for a file
  it can't find, a file that isn't a font, a `For` that isn't one of the fonts above,
  a `Scripts` name Unicode doesn't have, or a `Priority` that isn't an integer.

How the map's text is drawn:

- Text the bitmap font can draw (any Windows-1252 text, so all of vanilla's) is drawn
  with it, exactly as in the original. A registered font never changes it.
- Other text is split into runs by script. Each run uses the first registered font
  that stands in for that text's bitmap font, covers the run's script and has all its
  characters; otherwise the game's own TTF; characters still missing come from the
  system's fonts.
- Text in scripts is bytes. The engine reads them as UTF-8 when they are valid UTF-8
  with a character beyond ASCII, and as Windows-1252 otherwise. Write your strings in
  UTF-8 (save your `.nut` files as UTF-8). The original game shows UTF-8 text as
  Windows-1252 (`é` as `Ã©`), so a translation meant for both needs this engine.
- Register at load time (in `!mods_preload`, or when your mod's hooks run). A font
  registered later works too: text drawn after the registration uses it, and names
  already on the map are drawn again with it on the next frame. Registrations don't
  last between game starts: register on every load, as hooks are added on every load.

On the UI (the game's HTML pages, drawn by Chromium):

- Each registered font is added to every UI font family it stands in for, as an
  `@font-face` under that family's own name (`font-family: 'Cinzel-Bold'`), limited
  with `unicode-range` to the characters vanilla's fonts weren't made for (everything
  outside Windows-1252, and of those only its `Scripts`' if it names some, with the
  punctuation and marks those scripts share). Vanilla's text keeps vanilla's fonts.
  No CSS changes are needed: the UI's classes (`title-font-big`, `text-font-normal`, …)
  pick the mod's font for the characters it's for.
- For each character, the fonts are tried highest `Priority` first and, at the same
  priority, the later registration first, as on the map; then the family's own vanilla
  font; then the system's fonts, per character.
- The font file is served from the game's files as the UI's own fonts are
  (`coui://<path>`), and only loads when the page shows a character it's for. A font
  registered after the page is up reaches it on the next frame.
- The rules are in a `<style id="bb-modern-engine-fonts">` that the engine keeps last in
  the page's `<head>`. A mod's own CSS for other font families (its own
  `@font-face`) is unaffected; it can register its font too, by one of the families
  above, to cover vanilla's.

## Modern variants of the string library (`split3_2`, `format3_2`, 0.2.0)

The game runs Squirrel 3.0, and its scripts and mods rely on 3.0's string library.
Where this engine's newer Squirrel behaves differently, it behaves as 3.0 does, so
`split` and `format` give what they give in the original game. The newer behaviour is
still there, under the same name with a `3_2` suffix, for mods that want it. They're
root functions, so check for them before use:

```squirrel
local parts = ("split3_2" in ::getroottable()) ? ::split3_2(text, ",") : ::split(text, ",");
```

- `split3_2(str, separators, skipempty = false)`: Squirrel 3.2's `split`. Every
  character of `separators` separates, and empty tokens are kept:
  `split3_2("a,,b", ",")` is `["a", "", "b"]`, where the original's `split` gives
  `["a", "b"]`. With `skipempty` true, empty tokens are dropped. `str` ends at its
  first NUL; `separators` may contain one.
- `format3_2(fmt, ...)`: Squirrel 3.2's `format`. Unlike the original's `format`, it
  reads the whole format string (NULs included), takes a bool for `%d` (as 1 or 0),
  and rounds floats as C and IEEE 754 specify: an exact tie goes to the even digit,
  so `format3_2("%.0f", 2.5)` is `"2"` and `format3_2("%.2f", 0.125)` is `"0.12"`,
  where the original's `format` gives `"3"` and `"0.13"`. inf and NaN are written
  `inf`, `nan` and `-nan`. The text is the same on every platform: neither function
  uses the system's C library for floats.

## Portraits of world entities (`worldentity` images, 0.2.0)

A world entity's `getImagePath()` (`world_entity.nut`) returns
`worldentity(<random>,<id>)`, but the original game has no handler for it: the image
`coui://procedural/worldentity(...)` always fails to load there. The modern engine
answers it with a picture of the entity, so a mod can show a party, a settlement or a
location in its UI as it shows a brother:

```js
var image = $('<img/>');
image.attr('src', Path.PROCEDURAL + data.ImagePath); // a world entity's getImagePath()
```

Check for the modern engine first (`Hooks.hasMod("mod_modern_engine")` in the UI, or
`window.ModernEngine`; see above), so the original game keeps your fallback (in the
original, the image's `error` event fires, and an XHR for it ends with status 0).

The picture is the entity as the world map shows it at zoom 1:

- Its sprites that are visible, have a brush and aren't transparent (`Alpha` 0: a
  camp's fire by day) are drawn. Left out: sprites that keep their screen size at any
  zoom (`setSpriteScaling(name, false)`: the selection ring, a location's banner),
  sprites taken out of portraits with `setSpriteRenderToTexture(name, false)`, and any
  sprites named after the id: `worldentity(<random>,<id>,banner)` leaves out the
  banner, as `tacticalentity(...)` leaves out a brother's `socket`.
- Each sprite sits where the map puts it (its offset plus its brush's, scaled,
  mirrored and turned as set), in its own colour and alpha, in the map's order, without
  the time of day's light.
- The image is the drawn sprites' bounding box, in whole pixels, transparent around
  them; its colours are premultiplied by alpha, as the original's portraits are.
- The first argument is ignored: `getImagePath()` puts a random number there, so each
  call gives a new URL and the picture is drawn again.

Each handler finds only its own kind of entity, as the original's does:

- `tacticalentity(...)` shows battle units only (a brother in the roster included).
  For any other id, a world entity's included, it answers the original's fallback, a
  transparent 16×16 image, and logs `Failed to load procedural content "..."`.
- `worldentity(...)` shows world entities only. For any other id, a brother's
  included, or an entity with nothing to draw, the load fails (the `error` event,
  status 0) and the same warning is logged.

## Positional sounds pan by their place on the screen (0.3.0)

`Sound.play(file, volume, pos)` with a position plays the sound at that world point. In
the original game its pan says only which side of the camera the point is on: every
sound left of the screen's centre plays at the same pan (left 0.87, right 0.50), 5
units away or 500, and only sounds within a few units of the centre pan in between. The
modern engine pans by where the sound is on the screen, left to right:

- at the screen's centre (or straight above or below it), centred;
- further out, more to that side, as the angle `atan(dx / w)`, where `dx` is the
  sound's horizontal offset from the camera and `w` half the screen's width in world
  units at the current zoom;
- at the screen's edge and beyond, 45°: the original's pan for every off-centre sound.

The volume is unchanged: the same distance rolloff as the original's (full within 512
units of the camera, then `2000 · log10(d / 512)` millibels quieter, by the original's
rolloff factor), and the same split between the ears. Sounds without a position, and
the ambience's random pan, are as in the original.

A mod that works around the original's pan by moving each sound's position towards the
camera, so that it lands in the narrow band where the original pans in between, makes
every sound play near the centre on the modern engine. From 0.3.0 the modern engine
pans positional sounds by their place on the screen (0.2.0 pans as the original), so
such a mod should keep the position as it is there. Releases before 0.4.0 can't be told
apart by version (see above), so this treats them all as panning as the original:

```squirrel
if (::Hooks.hasMod("mod_modern_engine") && ::Hooks.getMod("mod_modern_engine").getVersion() >= ::Hooks.SQClass.ModVersion("0.4.0"))
{
	// The engine pans by the sound's place on the screen: play at the real position.
}
else
{
	// The original's pan: move the position into its narrow band as before.
}
```

## Transpiler hooks: changing a function's code (`mod.transpile`, 0.4.0)

Hook frameworks wrap a function: your code runs before or after it. A transpiler changes
the function itself, like Harmony's transpilers: a value in the middle of it, a call
into your own code at a point inside it, a step removed. The game ships compiled
scripts only, so a transpiler works on the function's compiled code, its bytecode.

You register a transpiler for a function in a script before that script loads. When the
script loads, the engine hands the transpiler the function's code; whatever the
transpiler leaves is checked and loaded in place of the original. Every closure made
from that function runs the changed code: every class level `inherit` and `new` make,
and every wrapper Modern Hooks or mod_hooks puts around it. There is no wrapper and no
cost per call.

The original game has none of this, so a mod that uses it requires the modern engine
(see the first section). Registering is a method of Modern Hooks' mod objects,
`mod.transpile`, so it needs Modern Hooks; the helpers for writing transpilers (listing
and disassembling a script's functions, the opcodes) are in `::ModernEngine.Transpiler`.

```squirrel
// scripts/!mods_preload/mod_my_mod.nut
local mod = ::Hooks.register("mod_my_mod", "1.0.0", "My Mod");
mod.require("mod_modern_engine >= 0.4.0");
mod.queue(function() {
	mod.transpile("scripts/skills/actives/slash", "onUse", function( _code ) {
		// The 0.25 the function multiplies by becomes 0.4 (other uses of 0.25 stay).
		_code.matcher().find(::ModernEngine.Transpiler.Op.Load, { literal = 0.25 }).setLiteral(0.4);
		// Before the call to getHitchance, call our own function with two of the
		// function's locals.
		_code.matcher()
			.find(::ModernEngine.Transpiler.Op.Call, { callee = "getHitchance" })
			.insertBefore(_code.callHook(::MyMod.onBeforeHitchance, ["this", "_targetTile"]));
	});
}, ::Hooks.QueueBucket.First);
```

### Registering

`mod.transpile(script, function, transpiler)`, on the mod object `::Hooks.register`
returns:

- `script`: the script's path, as `this.new` takes it (`"scripts/skills/actives/slash"`).
  Your mod's own scripts work too.
- `function`: which function in that script (see "Naming a function" below).
- `transpiler`: a function taking the code object, `_code`. It changes the code through
  `_code`'s methods; what it returns is ignored. `_code` can only be used until the
  transpiler returns.

`transpile` throws if there is no such script, if `function` names no function there or
several (the error lists the functions there are), or if the script has already loaded:
a transpiler changes a script's code as it loads, never after.

**Register in a queue function of `::Hooks.QueueBucket.First`**, as in the example. A
script loads when something first includes it or makes one of its classes, and mods'
queue functions in later buckets do: in a typical modded game, mods' Normal queue
functions load vanilla UI screens (`scripts/ui/screens/ui_module`, the stronghold
screen). By the First bucket every mod's preload file has run and no mod has loaded
anything yet; nearly all of the game's scripts load later still, after the queue. A
queue function, not your preload file's top level, also keeps the original game right:
there `transpile` doesn't exist, and `require` has to stop the game with Modern Hooks'
popup before your code calls it.

When a script has already loaded, the error says what loaded it and when:

```
mod_my_mod: transpile("scripts/ui/screens/ui_module", "connect"): "scripts/ui/screens/ui_module" has already loaded (by scripts/mods/mod_x/hooks.nut:12) during Modern Hooks' queue; call mod.transpile in a queue function of ::Hooks.QueueBucket.First
```

The scripts that run before any mod's code (`preload.nut`, everything in
`scripts/config/` and `scripts/dlc/`) can never be changed this way; their error says so.
Their functions sit in tables you can replace directly.

Several transpilers can change one function. They run in the order they were registered,
each on what the one before it left; in a queue bucket that is Modern Hooks' load order.

### Naming a function

A function is named by the names of the functions it is declared in, from the script's
top level down, joined by `.`:

| `function` | Is |
| --- | --- |
| `"onUse"` | `onUse` declared in the script's body: a class method in the table given to `inherit`, or a function at the top level |
| `"onUse.inner"` | `inner`, declared inside `onUse` |
| `"bar#1"` | the second function named `bar` under the same parent, counted from 0 in source order, when there are several |
| `"onUse.#0"` | the first anonymous function (`function () {}`, `@() …`) inside `onUse` |
| `""` | the script's top-level body itself |

A function's name is the one in its declaration: `function bar()` in a table or class,
or `local function bar()`, is `bar`; `function a::b::c()` is `c`; `x = function () {}`
is anonymous. Only that nesting is in the compiled code: the table, class or local a
function is stored in isn't, so it is no part of the name. The script and the function
are separate arguments, so `("scripts/foobar", "foo.bar")` and `("scripts/foobar/bar",
"foo")` can't be confused.

To see what there is, without loading the script:

- `::ModernEngine.Transpiler.listFunctions(script)` returns an array of
  `{ path, name, line, params }`, one for each function in the script, in source order:
  `path` is the name `transpile` takes, `name` the declared name (`null` when anonymous),
  `line` the source line it starts on, `params` its parameters' names (`this` first).
  `line` is the original source's line, which the decompiled scripts' line numbers can
  differ from.
- `::ModernEngine.Transpiler.printFunctions(script)` logs the same list.
- `::ModernEngine.Transpiler.disassemble(script, function)` returns that function's code
  as text, one instruction per line (also `_code.disassemble()`, for the code as it is
  while you change it).
- `::ModernEngine.Transpiler.preview(script, function, transpiler)` runs a transpiler on
  that function as `transpile` would, and returns `{ disassembly, skipped }`: the code
  it made, checked as below (or, when it skipped, the code unchanged and `skipped` its
  reason). It throws the error `transpile` would have reported. To try a transpiler
  without registering it, and in your mod's tests.

These read the file that would load (a mod's copy over the game's) and never run it,
so they don't count as loading it.

### Instructions

The code is a list of instructions, numbered from 0. An instruction is a table:

```squirrel
{ op = ::ModernEngine.Transpiler.Op.Load, a = 3, b = 0, c = 0, d = 0, target = null }
```

`op` is the opcode (`::ModernEngine.Transpiler.Op` holds them by name; the name itself, `"Load"`,
works too), `a` to `d` its four operands, and `target`, for an instruction that jumps,
the number of the instruction it jumps to. Read back (`get`), it also has `line`, the
source line the instruction reports in errors, and `literal`, the value of the literal
it reads when it reads one. When you give an instruction, keys you leave out are 0 (in
`set`: unchanged), and a register operand can be the name of a parameter or local
(`"this"`, `"_targetTile"`) where the instruction goes.

Jumps go to an instruction, not a distance, so inserting and removing never breaks them.
Code inserted in front of an instruction that jumps land on is skipped by those jumps;
pass `takeJumps` (or call `retarget`) when the jumps should run it. Code inserted in
front of an instruction reports its source line; code inserted after one, that one's.

`_code`'s methods (an argument written `name = default` may be left out or given as
`null`; every argument's type is checked, as for all natives, see "Natives check their
arguments' types" below):

| Method | Does |
| --- | --- |
| `len()` | The number of instructions |
| `get(i)`, `set(i, instruction)` | Read or change instruction `i` |
| `find(op, filter = null, from = 0)` | The number of the first instruction from `from` on with opcode `op` (`null`: any) that matches `filter`. Throws when there is none |
| `findAll(op = null, filter = null, count = null)` | The numbers of all that match. With `count`, throws unless exactly that many do |
| `has(op, filter = null)` | Whether any instruction matches. Doesn't throw |
| `callInfo(i)` | The call at `i` (see "Calls") |
| `lastWriteOf(register, before)` | The number of the instruction that last writes `register` (a number or a local's name) before instruction `before` runs, or `null` (see "Calls") |
| `insertBefore(i, instructions)`, `insertAfter(i, instructions)` | Insert an array of instruction tables; returns where the first went |
| `remove(i, count = 1)` | Remove instructions. Jumps to a removed one go to the one after it |
| `retarget(from, to)` | Send the jumps to instruction `from` to `to` instead |
| `matcher()` | A matcher over this code (below) |
| `callHook(function, arguments = [], into = null)` | The instructions that call `function` (any function: yours, a closure, a native) with `this` the root table and `arguments` (an array of registers or locals' names), and store what it returns in `into` (a register or a local's name; dropped when `null`). For `insertBefore`/`insertAfter`. It uses new registers, so no local is touched |
| `getLiterals()`, `getLiteral(i)`, `findLiteral(value)`, `addLiteral(value)` | The function's literal table, by index. Any value can be a literal, a function or table too. `findLiteral` throws when there is none |
| `replaceLiteral(old, new)` | Replace the literal `old` with `new` for every instruction that reads it; returns its index. Throws when there is none. To change one instruction's literal, use a matcher's `setLiteral` |
| `allocTemp()` | A new register no local uses |
| `registerOf(name, at = 0)` | The register of a parameter or local alive at instruction `at` |
| `getParams()` | The parameters' names, `this` first |
| `disassemble()` | The code as text |
| `skip(reason)` | Leave the function as it was (see "When the code isn't what you expect") |
| `getScript()`, `getFunction()` | What this is the code of |

A filter is a table with any of: `a`, `b`, `c`, `d` (that operand's value), `literal`
(the value of a literal the instruction reads; give `null` for the opcode to find any
instruction reading it, since the compiler often loads two literals with one `DLoad`:
`this.m.Name = "Slash"` is one), `callee` (the name of the function a call calls, when
it was looked up by name, as `this.getHitchance(…)`, `getHitchance(…)` and
`::Math.rand(…)` are; it matches both the `Call` and the `PrepCallK` that looks the name
up), `target` (the instruction a jump goes to).

A matcher walks the code from the start. `find(op, filter = null)` moves it to the next
instruction that matches, after the one it found last, and throws when there is none;
`tryFind(op, filter = null)` does the same but returns `null` (and stays put) when there
is none; `findCall(name)` moves it to the next call of the function named `name`.
Then: `get()`, `set(instruction)`, `pos()` (its number), `setLiteral(value)` (gives that
instruction a literal of its own: others that read the old one keep it; in a `DLoad`,
the one the find's `literal` filter matched), `renameCall(name)` (on a call: makes it
call the function named `name` instead, on the same object),
`insertBefore(instructions, takeJumps = false)`, `insertAfter(instructions)`, and
`remove()`. Each returns the matcher, so calls chain. A matcher keeps to the instruction
it found while `_code` inserts or removes others; once that instruction is removed, its
methods throw.

### Calls

A call `object.name(x, y)` is a `PrepCallK`, which looks `name` up in `object` and puts
the function and `this` in two registers, then code that puts each argument in the
registers after `this`, then the `Call`. To make a call use another function:

```squirrel
// Every ::Math.max in the function becomes ::Math.maxf; throws unless there are two.
_code.findAll(::ModernEngine.Transpiler.Op.PrepCallK, { callee = "max" }, 2);
local m = _code.matcher();
m.findCall("max").renameCall("maxf");
m.findCall("max").renameCall("maxf");
```

`_code.callInfo(i)`, with `i` the `Call` (or `TailCall`) or the `PrepCall`/`PrepCallK`
that sets it up, returns `{ call, load, name, function, this, args, result }`: `call`
the `Call`'s number, `load` the instruction that put the function in its register (or
`null`), `name` the function's name when this call looks it up by name, `function` and `this`
their registers, `args` the registers of the arguments after `this`, in order, and
`result` the register the result goes to (`null`: dropped).

A call looks its function up by name when the lookup is the call's own: a `PrepCallK`,
or a `GetK` or `Load` into a register no local holds. A call of a function kept in a
local (`local f = this.foo; f(); f(1);`) has no `name`: the name belongs to the local's
value, which every use of `f` reads. So `findCall` and the `callee` filter don't find
such a call, and `renameCall` on it throws; change the lookup itself (`set` or
`setLiteral` on its `load`) to change every use of the local.

`_code.lastWriteOf(register, before)` says which instruction computed a value: for
argument 1 of a call, `_code.lastWriteOf(info.args[1], info.call)`. It returns `null`
when nothing before writes the register (a parameter), or when the value could come
from more than one place: a jump from elsewhere lands between the write and `before`
(`x ? 1 : 2`, a loop that writes the register later), or a `catch` handler that puts the
exception in it does. It is `null` too when code outside the function could write the
register: a closure the function makes captures the local (it can write it whenever it
runs), or a call between the write and `before` runs in registers that include it (a
call's frame starts at its `this`). It never guesses.

### When it goes wrong

Lookups that find nothing throw, naming what they looked for: a game update can change
the code you expect, and a transpiler that did nothing would hide that. A transpiler
that throws, or whose code fails the checks below, changes nothing: the function loads
as the transpilers before it left it, and the error, naming your mod, the script and the
function, is logged and shown in Modern Hooks' popup.

### When the code isn't what you expect

Sometimes a transpiler can tell the code isn't what it was written for, and that this
is fine: a fix the game has since made itself, or another mod already made. Then ask
(`has`, `tryFind`, `lastWriteOf`) and call `_code.skip(reason)`:

```squirrel
mod.transpile("scripts/factions/faction", "addPlayerRelationEx", function( _code ) {
	local Op = ::ModernEngine.Transpiler.Op;
	if (_code.has(Op.PrepCallK, { callee = "maxf" }))
		return _code.skip("already uses maxf");
	_code.matcher().findCall("max").renameCall("maxf");
});
```

A skipped function loads as the transpilers before it left it, and the skip, with your
reason, is logged as a warning, not shown to the player. After `skip`, `_code` can't
change the code; a `skip` stands even when the transpiler throws after it, and the error
is reported as well, as any other. Anything the transpiler didn't expect should still
throw.

The VM doesn't check its code: a wrong register, literal or jump would corrupt memory
instead of raising an error. So every transpiler's result is checked before it loads,
and rejected (with the instruction at fault) unless:

- every register is below the function's register count (0xFF where an operand allows
  "none"), and literals, outer values and nested functions are in their tables;
- comparison, bitwise and kind operands are ones the VM handles;
- a call's registers (its first plus its argument count, at least 1 for `this`) and the
  register runs of `LoadNulls`, `Foreach` and `Yield` are inside the registers;
- jumps go to an instruction of the function, and no path runs past its last;
- exception traps (`PushTrap`/`PopTrap`) balance: every path reaches an instruction with
  the same number pushed, never pops more than it pushed, and returns with none;
- `Yield` is only in a generator; `NewObj` reserves between 0 and 2^20 slots;
  `LoadFloat` and a float `AppendArray` aren't used (see below).

`LoadFloat`, and `AppendArray` with a float, are a limit of Squirrel itself, from how it
handles 64-bit floats. These instructions keep the float in their 32-bit `b` operand, and
the VM reads it back as a whole float. That only works when floats are 32-bit, as in the
original game. This engine's floats are 64-bit, so the VM would read 8 bytes from the
4-byte operand, taking the rest of the instruction as the float's other half, and load a
wrong number with no error. Squirrel's own compiler never emits them when floats are
wider than the operand: it puts the float in the literal table and loads it. Do the
same, `Load` of `_code.addLiteral(1.5)`. The game's own scripts use `LoadFloat` (their
floats are 32-bit). The engine turns each one into a `Load` of a literal when it loads
them, so code a transpiler sees never contains one.

What a transpiler can't change: the function's parameters, the outer values it reads,
the functions declared in it, and whether it is a generator or takes `...`.

### Opcodes

Opcodes are the VM's. A later engine may change them; this section will say so, and
which release did. `rN` is a register, `lit` a literal's index, `→` a jump.

| `ModernEngine.Transpiler.Op` | `a` | `b` | `c` | `d` | Does |
| --- | --- | --- | --- | --- | --- |
| `Line` (0) | | line | | | Marks a line for the debugger |
| `Load` (1) | rA | lit | | | rA = literal |
| `LoadInt` (2) | rA | integer | | | rA = the integer |
| `LoadFloat` (3) | | | | | Not allowed (see above) |
| `DLoad` (4) | rA | lit | rC | lit | rA = literal b, rC = literal d |
| `TailCall` (5) | like `Call` | | | | Returns what the call returns |
| `Call` (6) | result r or 0xFF | function r | first argument r (`this`) | argument count | Calls |
| `PrepCall` (7) | rA | key r | object r | rD | rA = object[key], rD = object |
| `PrepCallK` (8) | rA | key lit | object r | rD | rA = object[literal], rD = object |
| `GetK` (9) | rA | key lit | object r | | rA = object[literal] |
| `Move` (10) | rA | rB | | | rA = rB |
| `NewSlot` (11) | result r or 0xFF | object r | key r | value r | object[key] <- value |
| `Delete` (12) | rA | object r | key r | | rA = delete object[key] |
| `Set` (13) | result r or 0xFF | object r | key r | value r | object[key] = value |
| `Get` (14) | rA | object r | key r | | rA = object[key] |
| `Eq` (15), `Ne` (16) | rA | rB, or lit when d ≠ 0 | rC | flag | rA = rC == (or !=) b |
| `Add` (17) `Sub` `Mul` `Div` `Mod` (21) | rA | rB | rC | | rA = rC + (−, ×, ÷, %) rB |
| `BitW` (22) | rA | rB | rC | 0 `&`, 2 `\|`, 3 `^`, 4 `<<`, 5 `>>`, 6 `>>>` | rA = rC op rB |
| `Return` (23) | 0xFF: no value | value r | | | Returns |
| `LoadNulls` (24) | first r | count | | | null into the registers |
| `LoadRoot` (25) | rA | | | | rA = the root table |
| `LoadBool` (26) | rA | 0 or 1 | | | rA = the bool |
| `DMove` (27) | rA | rB | rC | rD | rA = rB, rC = rD |
| `Jmp` (28) | | → | | | Jumps |
| `JCmp` (29) | rA | → | rC | 0 `>`, 2 `>=`, 3 `<`, 4 `<=`, 5 `<=>` | Jumps unless rC op rA |
| `Jz` (30) | rA | → | | | Jumps if rA is false |
| `SetOuter` (31) | result r or 0xFF | outer | value r | | outer = value |
| `GetOuter` (32) | rA | outer | | | rA = outer |
| `NewObj` (33) | rA | size, or base class r (−1: none) | attributes r or 0xFF (class) | 0 table, 1 array, 2 class | rA = a new one |
| `AppendArray` (34) | array r | value: r, lit, integer or bool | 0 r, 1 lit, 2 integer, 4 bool | | Appends |
| `CompArith` (35) | rA | object r << 16 \| value r | key r | operator (`'+'` …) | object[key] op= value |
| `Inc` (36), `PInc` (38) | rA | object r | key r | amount | ++object[key] (`PInc`: postfix) |
| `IncL` (37), `PIncL` (39) | rA (`PIncL`) | rB | | amount | ++rB (`PIncL`: postfix into rA) |
| `Cmp` (40) | rA | rB | rC | as `JCmp` | rA = rC op rB |
| `Exists` (41) | rA | object r | key r | | rA = key in object |
| `InstanceOf` (42) | rA | class r | object r | | rA = object instanceof class |
| `And` (43), `Or` (44) | rA | → | rC | | When rC is false (`Or`: true), rA = rC and it jumps |
| `Neg` `Not` `BwNot` (45–47) | rA | rB | | | rA = −rB, !rB, ~rB |
| `Closure` (48) | rA | nested function | environment r or 0xFF | | rA = a closure of it |
| `Yield` (49) | 0xFF: no value | value r | registers kept | | Yields (generators only) |
| `Resume` (50) | rA | generator r | | | rA = resume generator |
| `Foreach` (51) | container r | → (the loop's end) | first of 3 r (key, value, iterator) | | Next element, or jumps |
| `PostForeach` (52) | container r | → | | | After a generator's step |
| `Clone` (53), `TypeOf` (54) | rA | rB | | | rA = clone rB, typeof rB |
| `PushTrap` (55) | exception r | → (the catch) | | | Starts a `try` |
| `PopTrap` (56) | count | | | | Ends `try`s |
| `Throw` (57) | value r | | | | Throws |
| `NewSlotA` (58) | 1 attributes, 2 static | class r | key r (attributes r − 1) | value r | Adds a class member |
| `GetBase` (59) | rA | | | | rA = the function's base class |
| `Close` (60) | | first r | | | Closes outer values from that register |

## The engine fixes bugs in the game's scripts (0.4.0)

The modern engine fixes some bugs in the game's own scripts as they load, with
transpilers of its own registered before any mod's code runs (the list, and the setting
that turns them off: [differences.md](differences.md#bugs-in-the-games-scripts-that-bb-fixes)).
So:

- A mod's transpiler for one of these functions runs after the fix and sees the fixed
  code (`Math.maxf` where vanilla has `Math.max`, for example). Match what the function
  does, not one call's exact name, or check `_code.has(…)` and handle both.
- A hook that wraps one of these functions (Modern Hooks, mod_hooks) wraps the fixed
  function, as it would any other.
- A fix checks the call it changes and what goes into it (the object it is called on,
  its arguments), not just that the function has such a call. One that doesn't recognise
  the function (a game update or a mod's own copy of the script changed it) leaves it
  alone and logs a warning; it never fails a mod's code.
- On the original game nothing is fixed, so a mod that works around one of these bugs
  should keep working around it there.

## Natives check their arguments' types (0.4.0)

The original game checks only how many arguments a native gets. A wrong type passes
silently: a `null`, string or table given for a number reads garbage (`Math.abs(null)` is
the address of the script VM), a float given for an integer is truncated, any value given
for a string or bool is converted (`_out.writeString([1])` saves `"(array : 0x0EE9CC10)"`),
and any instance is read as whatever native object the native expects. A mod with such a
bug often looks like it works.

The modern engine checks every native argument's type and raises a script error instead,
in the words of Squirrel's own parameter check:

```
parameter 1 has an invalid type 'float' ; expected: 'integer'
parameter 2 has an invalid type 'vec2f' ; expected: 'vec2i'
property 'HeatCost': the value has an invalid type 'string' ; expected: 'integer|float'
parameter 1: expected an actor (scripts/entity/tactical/actor), got a 'tree'
```

- A number parameter takes an integer or a float; an integer parameter takes only an
  integer. Convert explicitly (`x.tointeger()`, or `Math.round(x)`; `Math.floor` and
  `Math.ceil` return floats in this game), which behaves the same on both engines.
- A string parameter takes only a string, a bool parameter only a bool (`!!x` or `x != 0`
  where a script has a number). The save streams' `writeString` and `writeBool` are the
  exception (see the table below).
- A native object parameter (`vec2f`, `vec2i`, `color`, a tile, a navigator's settings, …)
  takes only an object of that class, not another native class and not a table.
- An entity parameter takes the entity or a `WeakTableRef` to it, and the entity must be
  of the kind the native works on: an actor (`scripts/entity/tactical/actor`) for the
  tactical navigator's moves and costs; any battle entity
  (`scripts/entity/tactical/entity`) for the shaker, `copySpritesFrom` and
  `Tactical.addEntityToMap`; a world entity (`scripts/entity/world/world_entity`) for a
  world entity's `getDistanceTo`, `getDirectionTo` and `isVisibleToEntity`. A roster's
  `add` and `remove` take any unit a roster's `create` or `Tactical.spawnEntity` made,
  whatever its class (vanilla's casualty roster holds `player_corpse_stub`s). A
  `WeakTableRef` whose entity is gone still counts as no entity, as in the original.

Where vanilla's own scripts pass another type, the native still takes it, so vanilla and
mods doing the same keep working:

| Native | Also takes |
| --- | --- |
| `Math.rand(min, max)`, `Math.min`, `Math.max`, `Math.abs`, `Math.seedRandom` | a float (truncated) |
| `World.getTileSquare(x, y)` | float coordinates (truncated) |
| the tactical navigator's `getCostForPath` (fatigue) and `getTurnsRequiredForPath` (AP) | a float (truncated) |
| a sprite's `fadeToAlpha` (duration) | a float (truncated) |
| the tactical navigator settings' `HeatCost` | a float (truncated) |
| the save streams' `writeU8` … `writeI32` | a float (truncated as the original does) |
| the save streams' `writeString`, `writeBool` | any value, converted as the original converts it (`tostring` text, `null` as `"(null : 0x00000000)"`; truth), with a warning in the log naming its type: vanilla's flags save any value that isn't a number or bool with `writeString` |
| `Tactical.getEntityByID`, `World.getEntityByID` | `null` (no entity) |
| `Math.min`, `Math.max` | any value, read as the original reads it (the first as the second's value, the second as a large number), with a warning in the log naming its type: Legends' `getRosterTierCombat` passes `null` |

A mod that passes the right types works the same on both engines; nothing needs to check
which engine it runs on.