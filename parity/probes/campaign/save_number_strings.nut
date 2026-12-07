// mode: campaign seed=numberstrings
// The save stream's number writes given a string, and what a load reads back: Legends 20 keeps the asset manager's Look a string, vanilla writes it with writeU8.
local function p( _k, _f )
{
	local v;
	try { v = _f(); } catch (e) { v = "ERROR " + e; }
	::logInfo("PROBE " + _k + " = " + typeof v + " " + v);
}
local writers = ["U8", "I8", "U16", "I16", "U32", "I32", "F32", "Bool"];
local values = ["01", "7", "1.5", "x", ""];
local flags = ::World.Flags;
local onSerialize = flags.onSerialize, onDeserialize = flags.onDeserialize;
flags.onSerialize = function ( _out )
{
	foreach (w in writers)
		foreach (v in values)
			p("write" + w + "(\"" + v + "\")", @() _out["write" + w](v));
	_out.writeU8(42);
	return onSerialize(_out);
};
flags.onDeserialize = function ( _in )
{
	foreach (w in writers)
		foreach (v in values)
			p("read" + w + " of \"" + v + "\"", @() _in["read" + w]());
	p("readU8 after", @() _in.readU8());
	return onDeserialize(_in);
};
::World.State.m.IsAutosaving = false;
p("save", @() ::World.State.saveCampaign("bb_probe_numberstrings"));
flags.onSerialize = onSerialize;

::BbProbe.DeferDone = true;
local clear = ::Time.clearEvents, poll, check;
poll = @() ::Time.scheduleEvent(::TimeUnit.Real, 100, check, null);
check = function( _ )
{
	if (::World.State.m.CampaignToLoadFileName != null || ::LoadingScreen.isVisible()) return poll();
	::Time.clearEvents = clear;
	::World.Flags.onDeserialize = onDeserialize;
	::PersistenceManager.deleteStorage("bb_probe_numberstrings");
	::BbProbe.done();
};
::Time.clearEvents = function()
{
	clear.call(::Time);
	poll();
};
::World.State.m.CampaignLoadTime = -100.0;
::World.State.campaign_menu_module_onLoadPressed("bb_probe_numberstrings");
poll();
