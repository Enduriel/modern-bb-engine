// mode: campaign seed=tilefloats
// Tactical.getTileSquare and getTile(x, y) given floats, in a battle against bandits, the AI
// paused: which tile the original takes (Hardened's map info passes them Math.ceil's floats). A group of its own:
// it fights, and waits (`BbProbe.DeferDone`).

::BbProbe.DeferDone = true;
::__tileFloats <- {
	Waited = 0,
	function later( _ms, _f ) { ::Time.scheduleEvent(::TimeUnit.Real, _ms, _f, null); },
	function p( _k, _f )
	{
		local v;
		try { v = _f(); } catch (e) { v = "ERROR " + e; }
		::logInfo("PROBE " + _k + " = " + typeof v + " " + v);
	},
	function answerIntro( _ )
	{
		local screen = ::World.State.getEventScreen();
		if (screen != null && screen.isVisible()) screen.onButtonPressed(0);
		::__tileFloats.later(2500, ::__tileFloats.start);
	},
	function start( _ )
	{
		local st = ::World.State;
		local p = st.getLocalCombatProperties(st.getPlayer().getPos());
		p.CombatID = "Event";
		p.Entities = [];
		::Const.World.Common.addUnitsToCombat(p.Entities, ::Const.World.Spawn.BanditDefenders, 100, ::Const.Faction.Enemy);
		st.startScriptedCombat(p, false, false, true);
		::__tileFloats.later(50, ::__tileFloats.wait);
	},
	function wait( _ )
	{
		local P = ::__tileFloats, up = ("State" in ::Tactical) && ::Tactical.State != null;
		if (up) ::Tactical.State.m.IsAIPaused = true;
		up = up && ::Tactical.TurnSequenceBar.getActiveEntity() != null;
		if (!up && ++P.Waited < 1200)
		{
			P.later(50, P.wait);
			return;
		}
		if (up)
		{
			local at = @( _t ) _t.SquareCoords.X + "," + _t.SquareCoords.Y;
			P.p("getTileSquare(10, 12)", @() at(::Tactical.getTileSquare(10, 12)));
			P.p("getTileSquare(10.0, 12.0)", @() at(::Tactical.getTileSquare(10.0, 12.0)));
			P.p("getTileSquare(10.7, 12.2)", @() at(::Tactical.getTileSquare(10.7, 12.2)));
			P.p("getTileSquare(10.5, 12.5)", @() at(::Tactical.getTileSquare(10.5, 12.5)));
			P.p("getTileSquare(10.99, 12.99)", @() at(::Tactical.getTileSquare(10.99, 12.99)));
			P.p("getTile(10, 12)", @() at(::Tactical.getTile(10, 12)));
			P.p("getTile(10.7, 12.2)", @() at(::Tactical.getTile(10.7, 12.2)));
			P.p("getTile(10.5, 12.99)", @() at(::Tactical.getTile(10.5, 12.99)));
		}
		else P.p("battle", @() "ERROR the battle never began");
		::BbProbe.done();
	}
};
::__tileFloats.later(2500, ::__tileFloats.answerIntro);
