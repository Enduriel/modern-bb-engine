// mode: menu
// JSHandle.asyncCall given data whose tables hold a function or an instance (Reforged's perk
// trees hold their verifyPrerequisites): whether the call goes through. The main menu's
// isConnected takes the call and reads nothing.
local function p( _k, _f )
{
	local v;
	try { v = _f(); } catch (e) { v = "ERROR " + e; }
	::logInfo("PROBE " + _k + " = " + typeof v + " " + v);
}
local h = ::RootState.get("MainMenuState").m.MainMenuScreen.m.JSHandle;
local function send( _data )
{
	h.asyncCall("isConnected", _data);
	return "sent";
}
p("a function in a table", @() send({ a = 1, f = function () {} }));
p("a function in a table in an array", @() send([{ id = "x", verify = function () {} }, { id = "y" }]));
p("an instance in a nested table", @() send({ t = { handle = h, b = 2 } }));
