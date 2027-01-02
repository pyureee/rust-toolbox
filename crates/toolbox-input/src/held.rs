//! What the game gets while a held key repeats. The game sees the real key too, so the repeats of
//! a key that is really down go up and down again, and never leave it other than the player has it.
use super::{repeat::HeldKeys, wrapped, Binding, Key, PointerKeys, Stroke, ALT};
use anyhow::Result;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    MutexGuard, OnceLock,
};

pub(super) trait Keyboard: Send + Sync {
    /// Nothing else is sent while this is kept.
    fn exclusive(&self) -> MutexGuard<'_, ()>;
    fn closed(&self) -> bool;
    fn focused(&self) -> bool;
    /// Whether the player has this key down. Known before the game gets the event.
    fn physical(&self, code: u16) -> bool;
    fn modifiers(&self) -> u8;
    /// Whether the mouse pointer of the game keeps everything waiting; see [`super::Pointer`].
    fn pointer(&self, key: &Key) -> bool;
    /// Send at once, and remember which keys were left down here.
    fn emit(&self, strokes: &[Stroke]) -> Result<()>;
    fn owns(&self, code: u16) -> bool;
    /// The player's own hand holds it now, so it is not released from here.
    fn disown(&self, code: u16);
    /// Let go of everything that was left down here.
    fn release_owned(&self);
}
/// Keeps presses back while the game shows its mouse pointer.
#[derive(Default)]
pub(super) struct Pointer {
    rule: OnceLock<PointerKeys>,
    /// It was seen without one. If that never happens, Windows can't tell, and nothing waits.
    hides: AtomicBool,
}
impl Pointer {
    pub fn start(&self, keys: PointerKeys) {
        let _ = self.rule.set(keys);
    }
    pub fn waits(&self, key: &Key, modifiers: u8, shown: impl FnOnce() -> bool) -> bool {
        let Some(keys) = self.rule.get() else { return false };
        let waits = key.is_mouse()
            || match keys {
                PointerKeys::Never => false,
                PointerKeys::Unless { chat, alt_is_used } => !chat.load(Ordering::Acquire) && !(*alt_is_used && modifiers & ALT != 0),
            };
        if !waits {
            return false;
        }
        if !shown() {
            self.hides.store(true, Ordering::Release);
            return false;
        }
        self.hides.load(Ordering::Acquire)
    }
}
impl<K: Keyboard> HeldKeys for K {
    /// Alt shows the cursor, and a tap would arrive as Alt+key.
    fn paused(&self, held: &Binding, target: &Binding) -> bool {
        (held.modifiers | target.modifiers) & ALT == 0 && self.modifiers() & ALT != 0 || self.pointer(&target.key)
    }
    fn tap(&self, binding: &Binding) -> Result<()> {
        let _alone = self.exclusive();
        if self.closed() || !self.focused() {
            return Ok(());
        }
        let down = self.physical(binding.key.code);
        let sent = self.emit(&wrapped(binding, &[!down, down], self.modifiers()));
        settle(self, &binding.key, sent, down)
    }
    fn begin(&self, binding: &Binding) -> Result<Option<bool>> {
        let _alone = self.exclusive();
        if self.closed() || !self.focused() {
            return Ok(None);
        }
        let down = !self.physical(binding.key.code);
        match self.emit(&wrapped(binding, &[down], self.modifiers())) {
            Ok(()) => Ok(Some(down)),
            error => settle(self, &binding.key, error, down).map(|()| None),
        }
    }
    /// Also after closing or a switch to another window, because the first half was sent already.
    fn finish(&self, binding: &Binding, sent: bool) -> Result<()> {
        let _alone = self.exclusive();
        let code = binding.key.code;
        let down = self.physical(code);
        if down == sent {
            // The player did the other half.
            if sent {
                self.disown(code);
            }
            return Ok(());
        }
        // Another window gets no press, and a release only of what is still down from here.
        if !self.focused() && (down || !self.owns(code)) {
            return Ok(());
        }
        let sent = self.emit(&wrapped(binding, &[down], self.modifiers()));
        settle(self, &binding.key, sent, down)
    }
    /// The last tap may have left the key down for the player to let go of, but the game never
    /// hears of that if another program, such as a script, keeps the release to itself.
    fn end(&self, binding: &Binding) -> Result<()> {
        let _alone = self.exclusive();
        if self.physical(binding.key.code) || !self.focused() {
            return Ok(());
        }
        let sent = self.emit(&[Stroke { key: binding.key.clone(), down: false }]);
        settle(self, &binding.key, sent, false)
    }
}
/// Compare with the player's hand until it did not move since the last stroke. A change that is
/// seen only after this reaches the game after that stroke, so the game ends up right by itself.
fn settle<K: Keyboard + ?Sized>(keyboard: &K, key: &Key, mut result: Result<()>, last: bool) -> Result<()> {
    // After an error nobody knows what arrived, so that is sent once more.
    let mut last = result.is_ok().then_some(last);
    loop {
        let down = keyboard.physical(key.code);
        if last == Some(down) || down && !keyboard.focused() {
            break;
        }
        if let Err(error) = keyboard.emit(&[Stroke { key: key.clone(), down }]) {
            result = result.and(Err(error));
            last = None;
            break;
        }
        last = Some(down);
    }
    if last == Some(true) {
        keyboard.disown(key.code);
    }
    if result.is_err() {
        keyboard.release_owned();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::{
        chord,
        repeat::{RepeatRequest, Worker},
        Gesture, CTRL, SHIFT,
    };
    use super::*;
    use std::{
        collections::{BTreeMap, BTreeSet, VecDeque},
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        },
        thread::sleep,
        time::{Duration, Instant},
    };
    const Q: u16 = 81;
    const X: u16 = 88;
    const RIGHT: u16 = 2;
    const LCTRL: u16 = 162;
    const LALT: u16 = 164;

    #[derive(Clone, Copy, Debug)]
    enum Happens {
        Hand(u16, bool),
        LosesFocus,
        Closes,
    }
    use Happens::*;
    /// A hand, a game and what is sent between them. Nothing here reaches Windows.
    #[derive(Default)]
    struct World {
        physical: BTreeSet<u16>,
        /// Known to the hook, but not in the game yet.
        on_the_way: Option<(u16, bool)>,
        game: BTreeMap<u16, bool>,
        log: Vec<(u16, bool)>,
        owned: BTreeMap<u16, Key>,
        unfocused: bool,
        pointer: bool,
        closed: bool,
        /// Single steps, each with the number of the call before which it is done.
        plan: VecDeque<(usize, Option<Happens>)>,
        calls: usize,
        emits: usize,
        /// The number of the emit that fails, and how many strokes still arrive.
        fails: Option<(usize, usize)>,
    }
    impl World {
        fn arrives(&mut self, code: u16, down: bool) {
            self.game.insert(code, down);
            self.log.push((code, down));
        }
        fn step(&mut self, step: Option<Happens>) {
            match step {
                Some(Hand(code, down)) => {
                    if down {
                        self.physical.insert(code);
                    } else {
                        self.physical.remove(&code);
                    }
                    self.on_the_way = Some((code, down));
                }
                Some(LosesFocus) => self.unfocused = true,
                Some(Closes) => self.closed = true,
                None => {
                    if let Some((code, down)) = self.on_the_way.take() {
                        self.arrives(code, down);
                    }
                }
            }
        }
        fn call(&mut self) {
            while self.plan.front().is_some_and(|(at, _)| *at <= self.calls) {
                let (_, step) = self.plan.pop_front().unwrap();
                self.step(step);
            }
            self.calls += 1;
        }
    }
    #[derive(Default)]
    struct Model {
        alone: Mutex<()>,
        world: Mutex<World>,
    }
    impl Model {
        fn holding(keys: &[u16]) -> Self {
            let model = Self::default();
            keys.iter().for_each(|&key| model.hand(key, true));
            model
        }
        fn hand(&self, code: u16, down: bool) {
            let mut world = self.world.lock().unwrap();
            world.step(Some(Hand(code, down)));
            world.step(None);
        }
        fn log(&self) -> Vec<(u16, bool)> {
            self.world.lock().unwrap().log.clone()
        }
        fn game(&self, code: u16) -> bool {
            self.world.lock().unwrap().game.get(&code) == Some(&true)
        }
    }
    impl Keyboard for Model {
        fn exclusive(&self) -> MutexGuard<'_, ()> {
            self.alone.lock().unwrap()
        }
        fn closed(&self) -> bool {
            let mut world = self.world.lock().unwrap();
            world.call();
            world.closed
        }
        fn focused(&self) -> bool {
            let mut world = self.world.lock().unwrap();
            world.call();
            !world.unfocused
        }
        fn physical(&self, code: u16) -> bool {
            let mut world = self.world.lock().unwrap();
            world.call();
            world.physical.contains(&code)
        }
        fn pointer(&self, _: &Key) -> bool {
            self.world.lock().unwrap().pointer
        }
        fn modifiers(&self) -> u8 {
            let mut world = self.world.lock().unwrap();
            world.call();
            [(LCTRL, CTRL), (LALT, ALT)].iter().filter(|(code, _)| world.physical.contains(code)).map(|(_, flag)| flag).sum()
        }
        fn emit(&self, strokes: &[Stroke]) -> Result<()> {
            let mut world = self.world.lock().unwrap();
            world.call();
            let number = world.emits;
            world.emits += 1;
            let failure = world.fails.filter(|(at, _)| *at == number).map(|(_, arrive)| arrive);
            for stroke in strokes.iter().take(failure.unwrap_or(usize::MAX)) {
                if stroke.down {
                    world.owned.insert(stroke.key.code, stroke.key.clone());
                } else {
                    world.owned.remove(&stroke.key.code);
                }
                world.arrives(stroke.key.code, stroke.down);
            }
            anyhow::ensure!(failure.is_none(), "recorded failure");
            Ok(())
        }
        fn owns(&self, code: u16) -> bool {
            self.world.lock().unwrap().owned.contains_key(&code)
        }
        fn disown(&self, code: u16) {
            self.world.lock().unwrap().owned.remove(&code);
        }
        fn release_owned(&self) {
            let up: Vec<_> = {
                let mut world = self.world.lock().unwrap();
                let keys = std::mem::take(&mut world.owned);
                keys.into_values().filter(|key| !world.physical.contains(&key.code)).map(|key| Stroke { key, down: false }).collect()
            };
            if !up.is_empty() {
                let _ = self.emit(&up);
            }
        }
    }

    /// Two taps as the worker sends them, and the end of the session if it closed.
    fn repeat(model: &Model, held: &Binding, target: &Binding, lasts: bool) {
        for _ in 0..2 {
            if !model.physical(held.key.code) || !model.focused() {
                break;
            }
            if model.paused(held, target) {
                continue;
            }
            let sent = if lasts {
                model.begin(target).and_then(|sent| sent.map_or(Ok(()), |sent| model.finish(target, sent)))
            } else {
                model.tap(target)
            };
            if sent.is_err() {
                break;
            }
        }
        let _ = model.end(target);
        if model.world.lock().unwrap().closed {
            model.release_owned();
        }
    }
    /// Every way to spread these events over the calls, with the hook and the game apart.
    fn every_order(held: &str, target: &str, lasts: bool, start: &[u16], events: &[Happens], fails: Option<(usize, usize)>, check: impl Fn(&World)) {
        let (held, target) = (Binding::parse(held).unwrap(), Binding::parse(target).unwrap());
        let steps: Vec<_> = events.iter().flat_map(|&event| [Some(event), None]).collect();
        // More calls than two taps make, so that everything can also happen afterwards.
        const CALLS: usize = 22;
        let mut at = vec![0; steps.len()];
        loop {
            let model = Model::holding(start);
            {
                let mut world = model.world.lock().unwrap();
                world.plan = at.iter().copied().zip(steps.iter().copied()).collect();
                world.fails = fails;
            }
            repeat(&model, &held, &target, lasts);
            let mut world = model.world.lock().unwrap();
            assert!(world.calls <= CALLS || world.plan.is_empty(), "{} calls", world.calls);
            while let Some((_, step)) = world.plan.pop_front() {
                world.step(step);
            }
            for (code, down) in &world.game {
                assert!(!down || world.physical.contains(code), "{code} is stuck: {at:?} {events:?} {:?}", world.log);
            }
            check(&world);
            // The next positions that don't go backwards.
            let Some(last) = at.iter().rposition(|&at| at < CALLS) else { break };
            let next = at[last] + 1;
            at[last..].fill(next);
        }
    }
    fn same_as_the_hand(world: &World) {
        for code in &world.physical {
            assert_eq!(world.game.get(code), Some(&true), "{code} is up in the game: {:?}", world.log);
        }
    }
    fn of(log: &[(u16, bool)], code: u16) -> Vec<bool> {
        log.iter().filter(|(key, _)| *key == code).map(|(_, down)| *down).collect()
    }
    fn alternates(log: &[bool]) -> bool {
        log.windows(2).all(|pair| pair[0] != pair[1])
    }

    #[test]
    fn a_held_key_goes_up_and_down_and_another_target_down_and_up() {
        for (key, code, lasts) in [("q", Q, false), ("right-click", RIGHT, true)] {
            let binding = Binding::parse(key).unwrap();
            let model = Model::holding(&[code]);
            repeat(&model, &binding, &binding, lasts);
            model.hand(code, false);
            assert_eq!(of(&model.log(), code), [true, false, true, false, true, false]);
            assert!(model.world.lock().unwrap().owned.is_empty());

            let model = Model::holding(&[X]);
            repeat(&model, &Binding::parse("x").unwrap(), &binding, lasts);
            assert_eq!(of(&model.log(), code), [true, false, true, false, false]);
        }
    }
    #[test]
    fn no_order_of_events_leaves_a_key_other_than_the_hand_has_it() {
        for lasts in [false, true] {
            for events in [
                &[Hand(Q, false)][..],
                &[Hand(Q, false), Hand(Q, true)],
                &[Hand(Q, false), Hand(Q, true), Hand(Q, false)],
                &[Hand(LALT, true), Hand(Q, false)],
                &[Closes, Hand(Q, false)],
            ] {
                every_order("q", "q", lasts, &[Q], events, None, same_as_the_hand);
            }
            for events in [&[Hand(X, false)][..], &[Hand(Q, true), Hand(X, false)], &[Hand(Q, true), Hand(Q, false)], &[Closes, Hand(X, false)]] {
                every_order("x", "q", lasts, &[X], events, None, same_as_the_hand);
            }
            // Another window gets no press, so only a stuck key would be wrong.
            for events in [&[LosesFocus, Hand(Q, false)][..], &[Hand(Q, false), LosesFocus]] {
                every_order("q", "q", lasts, &[Q], events, None, |_| {});
            }
            every_order("x", "q", lasts, &[X], &[LosesFocus, Hand(X, false)], None, |_| {});
        }
    }
    #[test]
    fn a_failure_leaves_no_key_behind() {
        for lasts in [false, true] {
            for emit in 0..4 {
                for arrive in 0..4 {
                    let fails = Some((emit, arrive));
                    every_order("ctrl+q", "ctrl+q", lasts, &[LCTRL, Q], &[Hand(Q, false)], fails, same_as_the_hand);
                    every_order("x", "ctrl+q", lasts, &[X], &[Hand(X, false)], fails, same_as_the_hand);
                }
            }
        }
    }
    #[test]
    fn missing_modifiers_stay_balanced() {
        for lasts in [false, true] {
            every_order("ctrl+q", "ctrl+q", lasts, &[LCTRL, Q], &[Hand(LCTRL, false), Hand(Q, false)], None, |world| {
                assert!(alternates(&of(&world.log, 17)), "{:?}", world.log);
            });
        }
        let binding = Binding::parse("ctrl+q").unwrap();
        let model = Model::holding(&[Q]);
        model.tap(&binding).unwrap();
        assert_eq!(model.log(), [(Q, true), (17, true), (Q, false), (Q, true), (17, false)]);
    }
    #[test]
    fn alt_pauses_unless_the_binding_has_it() {
        let [q, alt_q, shift_q] = ["q", "alt+q", "shift+q"].map(|key| Binding::parse(key).unwrap());
        let model = Model::holding(&[Q]);
        assert!(!model.paused(&q, &q));
        model.hand(LCTRL, true);
        assert!(!model.paused(&q, &q));
        model.hand(LALT, true);
        assert!(model.paused(&q, &q) && model.paused(&shift_q, &shift_q));
        assert!(!model.paused(&alt_q, &alt_q) && !model.paused(&alt_q, &q) && !model.paused(&q, &alt_q));
    }
    #[test]
    fn single_sends_are_as_they_were() {
        let binding = Binding::parse("ctrl+shift+q").unwrap();
        let sent = |gesture, modifiers| chord(&binding, gesture, modifiers).iter().map(|s| (s.key.code, s.down)).collect::<Vec<_>>();
        assert_eq!(sent(Gesture::Tap, 0), [(16, true), (17, true), (Q, true), (Q, false), (17, false), (16, false)]);
        assert_eq!(sent(Gesture::Tap, SHIFT | CTRL), [(Q, true), (Q, false)]);
        assert_eq!(sent(Gesture::Down, SHIFT), [(17, true), (Q, true), (17, false)]);
        assert_eq!(sent(Gesture::Up, SHIFT), [(17, true), (Q, false), (17, false)]);
    }

    /// The real worker with the model. What isn't held goes to the game as a chord.
    fn worker(model: &Arc<Model>) -> Worker {
        let sender = model.clone();
        let send = move |binding: &Binding, gesture| sender.emit(&chord(binding, gesture, 0)).map(|()| true);
        Worker::with_held(Arc::new(send), model.clone()).unwrap()
    }
    fn start(worker: &Worker, model: &Arc<Model>, held: Option<&str>, target: &str, press: u64, pause: Option<Arc<AtomicBool>>) {
        let held = held.map(|key| Binding::parse(key).unwrap());
        let (hand, code) = (model.clone(), held.as_ref().map(|key| key.key.code));
        worker
            .start(RepeatRequest {
                binding: Binding::parse(target).unwrap(),
                duration: Duration::from_secs(10),
                interval: Duration::from_millis(2),
                press: Duration::from_millis(press),
                held,
                stop_on_cast: None,
                keep_alive: Some(Arc::new(move || code.is_none_or(|code| hand.world.lock().unwrap().physical.contains(&code)))),
                pause,
                on_error: Arc::new(|error| panic!("{error}")),
            })
            .unwrap();
    }
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            sleep(Duration::from_millis(1));
        }
    }
    fn goes_on(model: &Model, code: u16) {
        let before = of(&model.log(), code).len();
        until("goes on", || of(&model.log(), code).len() >= before + 4);
    }
    fn is_quiet(model: &Model) {
        sleep(Duration::from_millis(40));
        let before = model.log();
        sleep(Duration::from_millis(40));
        assert_eq!(model.log(), before);
    }
    #[test]
    fn alt_stops_the_taps_and_letting_go_of_it_continues_them() {
        for (key, code, press) in [("q", Q, 0), ("right-click", RIGHT, 3)] {
            let model = Arc::new(Model::holding(&[code]));
            let worker = worker(&model);
            start(&worker, &model, Some(key), key, press, None);
            goes_on(&model, code);
            model.hand(LALT, true);
            is_quiet(&model);
            assert!(model.game(code), "still held, so still down");
            model.hand(LALT, false);
            goes_on(&model, code);
            // Let go during the pause: nothing comes after it.
            model.hand(LALT, true);
            is_quiet(&model);
            model.hand(code, false);
            model.hand(LALT, false);
            is_quiet(&model);
            assert!(!model.game(code));
            // The last one is only there in case the game was not told.
            let mut log = of(&model.log(), code);
            assert_eq!(log.pop(), Some(false));
            assert!(alternates(&log));
            worker.close();
        }
    }
    #[test]
    fn the_pointer_of_the_game_stops_the_taps_until_it_is_gone() {
        for (key, code, press) in [("q", Q, 0), ("alt+q", Q, 0), ("right-click", RIGHT, 3)] {
            let model = Arc::new(Model::holding(&[code]));
            let worker = worker(&model);
            start(&worker, &model, Some(key), key, press, None);
            goes_on(&model, code);
            model.world.lock().unwrap().pointer = true;
            is_quiet(&model);
            assert!(model.game(code), "still held, so still down");
            model.world.lock().unwrap().pointer = false;
            goes_on(&model, code);
            worker.close();
        }
    }
    #[test]
    fn only_a_pointer_that_comes_and_goes_counts() {
        let [q, click] = ["q", "left-click"].map(|key| Binding::parse(key).unwrap().key);
        let chat = Arc::new(AtomicBool::new(false));
        let unless = |alt_is_used| PointerKeys::Unless { chat: chat.clone(), alt_is_used };
        for (rule, keys, with_alt) in [(None, false, false), (Some(PointerKeys::Never), false, false), (Some(unless(false)), true, true), (Some(unless(true)), true, false)] {
            let pointer = Pointer::default();
            let waits = |key: &Key, modifiers, shown| pointer.waits(key, modifiers, || shown);
            let clicks = rule.is_some();
            if let Some(rule) = rule {
                pointer.start(rule);
            }
            // Windows never said that there is none, so this may be how the game always looks.
            assert!(!waits(&q, 0, true) && !waits(&click, 0, true));
            assert!(!waits(&q, 0, false) && !waits(&click, 0, false));
            for _ in 0..2 {
                assert_eq!((waits(&q, 0, true), waits(&q, CTRL, true), waits(&q, ALT, true)), (keys, keys, with_alt));
                assert_eq!((waits(&click, 0, true), waits(&click, ALT, true)), (clicks, clicks));
                // In the chat box the keys go on, so that one can see them.
                chat.store(true, Ordering::Release);
                assert!(!waits(&q, 0, true));
                assert_eq!(waits(&click, 0, true), clicks);
                chat.store(false, Ordering::Release);
                assert!(!waits(&q, 0, false) && !waits(&click, 0, false));
            }
        }
    }
    #[test]
    fn a_release_that_a_script_keeps_from_the_game_leaves_no_key_down() {
        for (key, code, press) in [("q", Q, 0), ("right-click", RIGHT, 3)] {
            let model = Arc::new(Model::holding(&[code]));
            let worker = worker(&model);
            start(&worker, &model, Some(key), key, press, None);
            goes_on(&model, code);
            model.world.lock().unwrap().physical.remove(&code);
            is_quiet(&model);
            assert!(!model.game(code));
            worker.close();
        }
    }
    #[test]
    fn a_binding_with_alt_and_a_burst_ignore_the_alt_pause() {
        let model = Arc::new(Model::holding(&[LALT, Q]));
        let worker = worker(&model);
        start(&worker, &model, Some("alt+q"), "alt+q", 0, None);
        goes_on(&model, Q);
        model.hand(Q, false);
        is_quiet(&model);
        start(&worker, &model, None, "q", 0, None);
        let before = of(&model.log(), Q).len();
        goes_on(&model, Q);
        worker.close();
        assert!(of(&model.log(), Q)[before..].chunks(2).all(|tap| tap == [true, false]));
    }
    #[test]
    fn a_burst_on_a_held_key_still_goes_down_and_up() {
        let model = Arc::new(Model::holding(&[Q]));
        let worker = worker(&model);
        start(&worker, &model, None, "q", 0, None);
        goes_on(&model, Q);
        worker.close();
        assert!(of(&model.log(), Q)[1..].chunks(2).all(|tap| tap == [true, false]));
    }
    #[test]
    fn a_newer_key_a_new_job_a_pause_and_closing_leave_the_key_down() {
        let model = Arc::new(Model::holding(&[RIGHT]));
        let worker = worker(&model);
        let chat = Arc::new(AtomicBool::new(false));
        for _ in 0..5 {
            start(&worker, &model, Some("right-click"), "right-click", 20, Some(chat.clone()));
            // The first half was sent, and the job is replaced before the second.
            until("half", || !model.game(RIGHT));
        }
        model.hand(Q, true);
        start(&worker, &model, Some("q"), "q", 0, None);
        goes_on(&model, Q);
        until("completed", || model.game(RIGHT));
        let clicks = of(&model.log(), RIGHT).len();
        goes_on(&model, Q);
        assert_eq!(of(&model.log(), RIGHT).len(), clicks);
        model.hand(Q, false);
        goes_on(&model, RIGHT);
        chat.store(true, Ordering::Release);
        is_quiet(&model);
        assert!(model.game(RIGHT));
        chat.store(false, Ordering::Release);
        until("half", || !model.game(RIGHT));
        worker.close();
        assert!(model.game(RIGHT) && !model.game(Q));
        // Q was let go, so it got one more release than it needs.
        let mut q = of(&model.log(), Q);
        assert_eq!(q.pop(), Some(false));
        assert!(alternates(&of(&model.log(), RIGHT)) && alternates(&q));
    }
}
