//! Calls into the waiting page that the game stopped waiting for (see the module notes
//! of [`super`]: a call into a page that waits travels as its request's answer, and its
//! result comes back as the page's next request, `resume`).
//!
//! When such a call times out, the page is still running it, and ends it with a
//! `resume` like any other: until then it takes nothing, and after it it waits again,
//! in that `resume`, where it waited before the call. The host keeps count of them
//! ([`Late`]), so that
//! - the late `resume` is known for what it is wherever it arrives
//!   ([`UiHost::take_late_result`]), not taken for a later call's result;
//! - the page is then where the game thinks it is: waiting again in the request it
//!   waited in (its park, or its own call into the game, still being served), or, if the
//!   game answered that request meanwhile (the park ended, the call was served), gone on
//!   with that answer ([`UiHost::answer_wait`]);
//! - the game's next call into the page waits for that `resume` (as long as any call
//!   may take) and then runs through it, instead of going to a page that can't take it
//!   and timing out in turn ([`UiHost::await_late_results`]).

use std::time::Instant;

use super::{CALL_TIMEOUT, Event, RequestKind, Serve, UiHost, recv};

/// A call into the waiting page that timed out, its result still to come.
pub(super) struct Late {
	/// When it was sent.
	sent: Instant,
	/// The answer to the request the page waited in, if the game gave it meanwhile: the
	/// late result is answered with it.
	owed: Option<String>,
}

impl Late {
	pub fn sent(sent: Instant) -> Late {
		Late { sent, owed: None }
	}
}

/// Keep the call sent at `sent`, which timed out, among the `overdue` ones. They are kept
/// in the order they were sent, not the order they timed out in: all of them are calls
/// into the waiting page nested one in the other (the game sends no call while the page
/// is in one that timed out, unless it is waiting in a request inside it, see
/// [`UiHost::await_late_results`]), so that is the order they nest in, and the page ends
/// them innermost first. An outer call can time out after one nested in it: the nested
/// one stops being waited for, the outer one goes on waiting until it runs out of time.
fn note(overdue: &mut Vec<Late>, sent: Instant) {
	let at = overdue.partition_point(|late| late.sent <= sent);
	overdue.insert(at, Late::sent(sent));
}

/// Keep `reply`, the game's answer to a request the page waited in, for the late result
/// of the call that went through that request. Each call into the waiting page went
/// through the request it waited in then, and the game answers those innermost first,
/// so `reply` belongs to the latest call not yet owed an answer: one that is was sent
/// through a request nested deeper, answered already.
fn owe(overdue: &mut [Late], reply: String) {
	if let Some(late) = overdue.iter_mut().rev().find(|late| late.owed.is_none()) {
		late.owed = Some(reply);
	}
}

impl UiHost {
	/// Answer the request the page waits in with `reply`. A page still in a call that
	/// timed out gets it once that call ends.
	pub(super) fn answer_wait(&self, reply: String) {
		match self.pending.take() {
			Some(responder) => responder.respond(reply),
			None => owe(&mut self.overdue.borrow_mut(), reply),
		}
	}

	/// `event`, unless it is the result of a call that timed out (the innermost such
	/// call's, the one sent last: they end innermost first). Then the page waits again where it did before the call,
	/// or goes on with the answer the game gave meanwhile, and nothing is left of the event.
	pub(super) fn take_late_result(&self, event: Event) -> Option<Event> {
		if !matches!(event, Event::Request { kind: RequestKind::Resume, .. }) {
			return Some(event);
		}
		let Some(late) = self.overdue.borrow_mut().pop() else { return Some(event) };
		let Event::Request { body, responder, .. } = event else { return None };
		// What the page has to do now comes with the result, as with any.
		let work = body.split_once('\n').map_or("", |(work, _)| work);
		self.rest.called(work, Instant::now());
		self.notes.borrow_mut().push(format!(
			"the page answered a call {:.3} s after it was sent; the game had stopped waiting for it",
			late.sent.elapsed().as_secs_f64()
		));
		match late.owed {
			Some(reply) => responder.respond(reply),
			None => {
				self.pending.replace(Some(responder));
			}
		}
		None
	}

	/// Before a call into the page: if the page is still in a call that timed out, with
	/// nothing it waits in to send this one through, wait until it has ended that call,
	/// for as long as a call may take, serving its own calls into the game meanwhile.
	pub(super) fn await_late_results(&self, serve: &mut Serve) -> Result<(), String> {
		let mut deadline = Instant::now() + CALL_TIMEOUT;
		while self.pending.borrow().is_none() && !self.overdue.borrow().is_empty() {
			let event = deadline.checked_duration_since(Instant::now()).and_then(|left| recv(&self.events, left));
			let Some(event) = event else {
				let sent = self.overdue.borrow().last().map_or(0.0, |late| late.sent.elapsed().as_secs_f64());
				let busy = format!("the page is still busy with a call sent {sent:.3} s ago");
				self.warn(&busy);
				return Err(busy);
			};
			let Some(event) = self.take_late_result(event) else { continue };
			match event {
				Event::Request {
					kind: RequestKind::Call | RequestKind::Task,
					body,
					responder,
				} => {
					self.serve(responder, &body, serve);
					deadline = Instant::now() + CALL_TIMEOUT;
				}
				Event::RendererGone(why) => {
					self.page_went(&why);
					self.deferred.borrow_mut().push_back(Event::RendererGone(why));
					return self.page_there();
				}
				other => self.deferred.borrow_mut().push_back(other),
			}
		}
		Ok(())
	}

	/// The page is gone: no late result will come.
	pub(super) fn forget_late_results(&self) {
		self.overdue.borrow_mut().clear();
	}

	/// How many calls that timed out the page has still to end.
	pub(super) fn late_results(&self) -> usize {
		self.overdue.borrow().len()
	}

	/// The call into the waiting page sent at `sent` timed out.
	pub(super) fn note_late(&self, sent: Instant) {
		note(&mut self.overdue.borrow_mut(), sent);
	}
}

#[cfg(test)]
mod tests {
	use std::time::{Duration, Instant};

	use super::{Late, note, owe};

	/// Two calls overdue at once, the second sent through the page's call into the game
	/// that the first one's page code made: the game answers that call first, then the
	/// park the first call went through. Each answer reaches the call sent through the
	/// request it answers, none is overwritten.
	#[test]
	fn answers_reach_the_calls_sent_through_what_they_answer() {
		let mut overdue = vec![Late::sent(Instant::now()), Late::sent(Instant::now())];
		owe(&mut overdue, "call".into());
		owe(&mut overdue, "park".into());
		let owed: Vec<_> = overdue.iter().map(|late| late.owed.as_deref()).collect();
		assert_eq!(owed, [Some("park"), Some("call")]);
		// With every call owed one, a further answer has nowhere to go.
		owe(&mut overdue, "more".into());
		let owed: Vec<_> = overdue.iter().map(|late| late.owed.as_deref()).collect();
		assert_eq!(owed, [Some("park"), Some("call")]);
	}

	/// A call nested in another, through the request the outer call's page code made into
	/// the game, times out, and the game answers that request; then the outer call times
	/// out too, and the game answers the request it went through. The page ends the
	/// nested call first, with the answer to the request it was sent through, then the
	/// outer one, with the other.
	#[test]
	fn an_outer_call_that_times_out_after_its_nested_one_is_ended_last() {
		let outer_sent = Instant::now();
		let nested_sent = outer_sent + Duration::from_millis(1);
		let mut overdue = Vec::new();
		note(&mut overdue, nested_sent);
		owe(&mut overdue, "the outer call's request".into());
		note(&mut overdue, outer_sent);
		owe(&mut overdue, "the park".into());
		let nested = overdue.pop().unwrap();
		assert_eq!(nested.sent, nested_sent);
		assert_eq!(nested.owed.as_deref(), Some("the outer call's request"));
		let outer = overdue.pop().unwrap();
		assert_eq!(outer.sent, outer_sent);
		assert_eq!(outer.owed.as_deref(), Some("the park"));
	}
}
