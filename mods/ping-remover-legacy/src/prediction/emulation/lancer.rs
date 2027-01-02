//! Lancer block cancels and resends.
//!
//! A block cancel ends the running skill on the client at once, but the server
//! only learns of it when something needs that skill to be over: the next cast
//! (block press, release and cast leave together) or the player walking off.
//! Casts leave without jitter padding. An early one is harmless because it is
//! repeated until the server answers, so the two behaviours belong together.
use super::*;

const RESEND_MS: f64 = 10.;
const ANSWER_MS: f64 = 540.;
/// Barrage takes its second press from about 190 ms in, at base speed.
const COMBO_MS: f64 = 150.;
const BLOCK_RESENDS: u8 = 4;
const BLOCK_STAMINA: f64 = 40.;
/// Entry and main skill bases that are sent without padding when pressed
/// directly. Casts issued by the entry sequence always are.
const PROMPT: [u32; 8] = [3, 5, 10, 13, 18, 21, 25, 28];
/// Smaller delays are ordinary jitter and not worth restarting timers for.
const LAG_MIN: f64 = 10.;
const LAG_MAX: f64 = 500.;

#[derive(Default)]
pub(super) struct Lancer {
    /// Local action already ended on the client, still running on the server.
    owed: Option<u32>,
    /// Unanswered casts in send order. Nothing after a refused one is sent, or
    /// a main would overtake its entry and land as the slow unchained variant.
    resends: std::collections::VecDeque<Resend>,
    ticking: bool,
}

struct Resend {
    local: u32,
    cast: CastRequest,
    block: Option<Value>,
    blocks_left: u8,
    sent: bool,
    refused: bool,
    deadline: f64,
    /// Set for casts whose repeat is itself a combo input. Copies stop before
    /// the server could take one as the next hit; a refusal allows more.
    burst: Option<(f64, f64)>,
}

impl Emulator {
    fn answer_window(&self) -> f64 {
        let (ping, jitter) = self.host.kernel.ping.values();
        let known = |v: f64| if v.is_finite() { v.max(0.) } else { 0. };
        (known(ping) + known(jitter) + ANSWER_MS).min(1500.)
    }

    /// True for casts that skip jitter padding and are repeated until answered.
    pub(super) fn lancer_prompt(&self, cast: &CastRequest) -> bool {
        self.host.kernel.library.job() == 1
            && (cast.lancer_entry.is_some()
                || cast.input.name == "C_START_SKILL"
                    && !cast.input.is_continue()
                    && PROMPT.contains(&(cast.input.skill() / 10000)))
    }

    /// End `local` on the client and leave its block for whoever needs it.
    pub fn block_cancel(&self, dispatch: &mut Dispatch, local: u32) -> Result<bool> {
        let action = self.host.kernel.core.action_snap();
        if !action.in_action || action.last_stage_id != local {
            return Ok(false);
        }
        self.state.lock().unwrap().lancer.owed = Some(local);
        self.has_owed.store(true, Ordering::Release);
        self.stop_owned(dispatch, Some(local))
    }

    /// The server confirmed `server`. When it started later than the ping
    /// explains, move the local action by as much. Otherwise the next skill goes
    /// out too early and is ignored, and a Lancer's block arrives before the last
    /// hit or is refused.
    pub(super) fn sync_server_start(self: &Arc<Self>, server: u32) -> Result<()> {
        let action = self.host.kernel.core.action_snap();
        // Chained Overhand Strike does this itself (`handle_slayer_ohs_confirm`).
        if self.host.kernel.library.job() == 2
            && action.last_stage_skill / 10000 == 8
            && action.last_stage_skill % 100 == 30
        {
            return Ok(());
        }
        let local = self.state.lock().unwrap().predictions.local(server);
        if !action.in_action
            || action.last_stage_skill_type != 1
            || local != Some(action.last_stage_id)
        {
            return Ok(());
        }
        let Some(ping) = self.host.kernel.ping.typical() else {
            return Ok(());
        };
        let lag = self.host.now() as f64 - action.last_stage_time - ping;
        if !(lag > LAG_MIN)
            || !self
                .host
                .kernel
                .core
                .delay_action_start(action.last_stage_id, lag.min(LAG_MAX) as u64)
        {
            return Ok(());
        }
        self.resync_timers(action.speed_real, true)
    }

    pub fn lancer_reset(&self) {
        self.has_owed.store(false, Ordering::Release);
        let mut state = self.state.lock().unwrap();
        // A running timer notices the empty list by itself.
        state.lancer.owed = None;
        state.lancer.resends.clear();
    }

    fn send_block(&self, dispatch: &mut Dispatch, packet: &Value) -> Result<()> {
        let mut packet = packet.clone();
        for press in [true, false] {
            packet["press"] = json!(press);
            self.send_raw_ref(dispatch, "C_PRESS_SKILL", &packet)?;
        }
        let server = self.host.kernel.core.action_snap().server_stage_id;
        let now = self.host.now();
        self.state.lock().unwrap().predictions.guard(now, server);
        Ok(())
    }

    /// Send the owed block, if the server still runs the skill it cancels.
    fn settle_block(
        &self,
        dispatch: &mut Dispatch,
        loc: &Value,
        w: &Value,
    ) -> Result<Option<Value>> {
        self.has_owed.store(false, Ordering::Release);
        let server_busy = self.host.kernel.core.action_snap().server_in_action == Some(true);
        let running = {
            let mut state = self.state.lock().unwrap();
            let Some(local) = state.lancer.owed.take() else {
                return Ok(None);
            };
            state.predictions.running(local).unwrap_or(server_busy)
        };
        if !running
            || !(self.host.kernel.library.stamina() >= BLOCK_STAMINA)
            || !self.host.enabled(Some(20200))?
            || !self.host.kernel.can_cast()
        {
            return Ok(None);
        }
        let packet = json!({"skill":{"id":20200,"type":1},"press":true,"loc":loc,"w":w});
        self.send_block(dispatch, &packet)?;
        Ok(Some(packet))
    }

    /// Settle the owed block right before `cast` goes out.
    pub(super) fn block_before(
        &self,
        dispatch: &mut Dispatch,
        cast: &CastRequest,
        castable: bool,
    ) -> Result<Option<Value>> {
        if !self.has_owed.load(Ordering::Acquire) {
            return Ok(None);
        }
        let skill = cast.input.skill();
        match skill / 10000 {
            _ if cast.input.press_opt() == Some(false) => return Ok(None),
            // These cancel the running skill themselves.
            2 | 11 | 26 | 29 => {
                self.has_owed.store(false, Ordering::Release);
                self.state.lock().unwrap().lancer.owed = None;
                return Ok(None);
            }
            _ if !castable => return Ok(None),
            _ => {}
        }
        if self
            .host
            .kernel
            .tables
            .typed(skill)
            .is_some_and(|t| t.only_after_defence_success || t.is_notimeline)
        {
            return Ok(None);
        }
        let event = cast.input.event_cow();
        self.settle_block(dispatch, &event["loc"], &event["w"])
    }

    /// A chained cast must not reach the server before its refused source has
    /// been accepted: the server would run the slow unchained version.
    pub(super) fn holds_chain(&self, cast: &CastRequest) -> bool {
        self.host.kernel.library.job() == 1
            && cast.chain_source.is_some()
            && self
                .state
                .lock()
                .unwrap()
                .lancer
                .resends
                .iter()
                .any(|r| Some(r.local) == cast.chain_source && (r.refused || !r.sent))
    }

    /// Repeat a predicted cast until the server answers it.
    pub(super) fn persist(
        self: &Arc<Self>,
        cast: CastRequest,
        local: u32,
        block: Option<Value>,
        sent: bool,
    ) -> Result<()> {
        let now = self.host.now() as f64;
        let deadline = now + self.answer_window();
        let action = self.host.kernel.core.action_snap();
        let burst = (action.last_stage_skill == 181100 || action.last_stage_skill / 10000 == 1)
            .then(|| {
                let speed = action.speed_real;
                let span = COMBO_MS / if speed > 0. { speed } else { 1. };
                (span, now + span)
            });
        self.state.lock().unwrap().lancer.resends.push_back(Resend {
            local,
            cast,
            blocks_left: if block.is_some() { BLOCK_RESENDS } else { 0 },
            block,
            sent,
            refused: false,
            deadline,
            burst,
        });
        self.schedule_resend()
    }

    fn schedule_resend(self: &Arc<Self>) -> Result<()> {
        let gen = {
            let mut state = self.state.lock().unwrap();
            if state.lancer.ticking || state.lancer.resends.is_empty() {
                return Ok(());
            }
            state.lancer.ticking = true;
            state.generation
        };
        let actor = self.clone();
        self.host.timer(RESEND_MS, move |_, dispatch| {
            {
                let mut state = actor.state.lock().unwrap();
                if state.generation != gen {
                    return Ok(());
                }
                state.lancer.ticking = false;
            }
            actor.resend(dispatch)?;
            actor.schedule_resend()
        })?;
        Ok(())
    }

    fn resend(&self, dispatch: &mut Dispatch) -> Result<()> {
        let host = &self.host;
        if self.closed.load(Ordering::Acquire)
            || host.kernel.library.job() != 1
            || !host.kernel.library.alive()
            || !host.kernel.can_cast()
            || !host.enabled(None)?
        {
            self.state.lock().unwrap().lancer.resends.clear();
            return Ok(());
        }
        let now = host.now() as f64;
        let window = self.answer_window();
        let current = host.kernel.core.action_snap().last_stage_id;
        let (inputs, failed) = {
            let mut state = self.state.lock().unwrap();
            let State {
                predictions,
                lancer,
                ..
            } = &mut *state;
            // Answered casts are done; replaced ones must not come back.
            lancer
                .resends
                .retain(|r| predictions.awaiting(r.local) && predictions.leads_to(r.local, current));
            let mut inputs = vec![];
            let mut failed = false;
            if lancer
                .resends
                .front()
                .is_some_and(|r| r.sent && now >= r.deadline)
            {
                let first = lancer.resends.pop_front().unwrap();
                // Silence keeps the animation. A refusal nothing overturned
                // in the whole window is final.
                failed = first.refused && predictions.fail(first.local, current);
                if failed {
                    lancer.resends.clear();
                }
            }
            for (at, r) in lancer.resends.iter_mut().enumerate() {
                // A follow-up's answer window begins once its source is answered.
                if at > 0 || !r.sent {
                    r.deadline = now + window;
                }
                r.sent = true;
                if !r.burst.is_some_and(|(_, until)| now > until) {
                    inputs.push(r.cast.input.clone());
                }
                if r.refused {
                    break;
                }
            }
            (inputs, failed)
        };
        for input in inputs {
            if host.enabled(Some(input.skill()))? {
                self.send_raw_input(dispatch, &input)?;
            }
        }
        if failed {
            self.helpers()?.hits.clear(host, dispatch)?;
            self.stop_owned(dispatch, Some(current))?;
        }
        Ok(())
    }

    /// Handle a server refusal of something still being repeated. True hides
    /// it from the client, which would otherwise drop the running animation.
    pub(super) fn lancer_refused(&self, dispatch: &mut Dispatch, skill: u32) -> Result<bool> {
        let now = self.host.now();
        let base = skill / 10000;
        let again = {
            let mut state = self.state.lock().unwrap();
            let State {
                predictions,
                lancer,
                ..
            } = &mut *state;
            if base == 2 {
                if !predictions.refuse_guard() {
                    return Ok(false);
                }
                lancer
                    .resends
                    .front_mut()
                    .filter(|r| r.blocks_left > 0 && predictions.awaiting(r.local))
                    .and_then(|r| {
                        r.blocks_left -= 1;
                        Some((r.block.clone()?, r.sent.then(|| r.cast.input.clone())))
                    })
            } else {
                if predictions.missed_matches(now, skill) {
                    return Ok(false);
                }
                if let Some(r) = lancer
                    .resends
                    .iter_mut()
                    .find(|r| r.cast.input.skill() / 10000 == base && predictions.awaiting(r.local))
                {
                    r.refused = true;
                    if let Some((span, until)) = r.burst.as_mut() {
                        *until = now as f64 + *span;
                    }
                    return Ok(true);
                }
                // Leftover copies of a cast the server already accepted.
                return Ok(PROMPT.contains(&base) && predictions.confirmed(skill));
            }
        };
        if let Some((block, input)) = again {
            self.send_block(dispatch, &block)?;
            if let Some(input) = input {
                self.send_raw_input(dispatch, &input)?;
            }
        }
        Ok(true)
    }

    pub(super) fn install_lancer(self: &Arc<Self>, dispatch: &mut Dispatch) -> Result<()> {
        let actor = self.clone();
        // Before the position plugin, which drops movement while the server
        // still runs a skill.
        self.host.hook_lazy_ro(
            dispatch,
            "C_PLAYER_LOCATION",
            options(-6., Some(false), Some(false)),
            move |host, dispatch, view, _| {
                if !actor.has_owed.load(Ordering::Acquire)
                    || host.kernel.library.job() != 1
                    || !host.enabled(None)?
                {
                    return Ok(None);
                }
                let ver = view.version();
                let fields = view.parsed(dispatch)?;
                let event = crate::game_model::shared_packet(dispatch, ver, fields);
                // 0 is running, the others include falling and standing still.
                if event["type"] == 0 && !host.kernel.core.action_snap().in_action {
                    actor.settle_block(dispatch, &event["loc"], &event["w"])?;
                }
                Ok(None)
            },
        )?;
        Ok(())
    }
}
