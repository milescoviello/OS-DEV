const NUMBERS: u16 = 0x1000;
pub const WINDOW: u16 = 64;

fn since(number: u16, earlier: u16) -> u16 {
    number.wrapping_sub(earlier) % NUMBERS
}

/// In a group of frames each is confirmed on its own, so one that has to be sent again comes behind the later ones.
pub struct Reordering<T> {
    next: u16,
    waiting: [Option<T>; WINDOW as usize],
    waits_since: Option<u64>,
}

impl<T> Reordering<T> {
    pub fn new(first: u16) -> Self {
        Self { next: first % NUMBERS, waiting: [const { None }; WINDOW as usize], waits_since: None }
    }

    fn release_next(&mut self) -> Option<T> {
        let item = self.waiting[usize::from(self.next % WINDOW)].take();
        self.next = (self.next + 1) % NUMBERS;
        item
    }

    fn release_ready(&mut self, now: u64, out: &mut impl FnMut(T)) {
        while self.waiting[usize::from(self.next % WINDOW)].is_some() {
            self.release_next().into_iter().for_each(&mut *out);
            self.waits_since = None;
        }
        if self.waiting.iter().any(Option::is_some) {
            self.waits_since.get_or_insert(now);
        } else {
            self.waits_since = None;
        }
    }

    /// The other side gives up on everything before `first`.
    pub fn move_to(&mut self, first: u16, now: u64, out: &mut impl FnMut(T)) {
        let distance = since(first, self.next);
        if distance >= NUMBERS / 2 {
            return;
        }
        (0..distance.min(WINDOW)).filter_map(|_| self.release_next()).for_each(&mut *out);
        self.next = first % NUMBERS;
        self.release_ready(now, out);
    }

    pub fn take(&mut self, number: u16, item: T, now: u64, out: &mut impl FnMut(T)) {
        let distance = since(number, self.next);
        if distance >= NUMBERS / 2 {
            return;
        }
        if distance >= WINDOW {
            self.move_to(number.wrapping_sub(WINDOW - 1) % NUMBERS, now, out);
        }
        self.waiting[usize::from(number % WINDOW)].get_or_insert(item);
        self.release_ready(now, out);
    }

    pub fn is_waiting(&self) -> bool {
        self.waits_since.is_some()
    }

    pub fn finish(mut self, out: &mut impl FnMut(T)) {
        (0..WINDOW).filter_map(|_| self.release_next()).for_each(out);
    }

    pub fn give_up_waiting(&mut self, now: u64, out: &mut impl FnMut(T)) {
        const LONGEST_MS: u64 = 100;
        if self.waits_since.is_none_or(|since| now < since + LONGEST_MS) {
            return;
        }
        while self.waiting[usize::from(self.next % WINDOW)].is_none() {
            self.next = (self.next + 1) % NUMBERS;
        }
        self.waits_since = None;
        self.release_ready(now, out);
    }
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    fn after(first: u16, numbers: &[u16]) -> Vec<u16> {
        let (mut reordering, mut out) = (Reordering::new(first), Vec::new());
        numbers.iter().for_each(|&number| reordering.take(number, number, 0, &mut |item| out.push(item)));
        out
    }

    #[test]
    fn frames_come_out_in_order_and_once() {
        assert_eq!(after(5, &[5, 6, 8, 9, 6, 7, 9, 10]), [5, 6, 7, 8, 9, 10]);
        assert_eq!(after(4094, &[4095, 0, 4094, 1]), [4094, 4095, 0, 1]);
        assert_eq!(after(100, &[99, 40, 100]), [100]);
    }

    #[test]
    fn a_frame_behind_the_window_moves_it() {
        assert_eq!(after(0, &[1, 63]), []);
        assert_eq!(after(0, &[1, 63, 64]), [1]);
        assert_eq!(after(0, &[1, 63, 65]), [1]);
        assert_eq!(after(0, &[1, 3, 1000, 937]), [1, 3, 937]);
    }

    #[test]
    fn what_never_comes_is_not_waited_for() {
        let (mut reordering, mut out) = (Reordering::new(0), Vec::new());
        for (number, now) in [(1, 10), (2, 50), (5, 60)] {
            reordering.take(number, number, now, &mut |item| out.push(item));
        }
        reordering.give_up_waiting(109, &mut |item| out.push(item));
        assert_eq!(out, []);
        reordering.give_up_waiting(110, &mut |item| out.push(item));
        assert_eq!(out, [1, 2]);
        reordering.give_up_waiting(209, &mut |item| out.push(item));
        assert_eq!(out, [1, 2]);
        reordering.give_up_waiting(210, &mut |item| out.push(item));
        assert_eq!(out, [1, 2, 5]);
        reordering.take(8, 8, 300, &mut |item| out.push(item));
        reordering.move_to(7, 300, &mut |item| out.push(item));
        assert_eq!(out, [1, 2, 5]);
        reordering.move_to(8, 300, &mut |item| out.push(item));
        assert_eq!((&out[..], reordering.is_waiting()), (&[1, 2, 5, 8][..], false));
        reordering.take(12, 12, 300, &mut |item| out.push(item));
        assert!(reordering.is_waiting());
        reordering.finish(&mut |item| out.push(item));
        assert_eq!(out, [1, 2, 5, 8, 12]);
    }
}
