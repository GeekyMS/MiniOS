//! A program's tickets (D66): the kernel keeps the list, the program only
//! names entries in it by number.

/// How many tickets one program can hold.
pub const SLOTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ticket {
    /// May show text.
    Print,
    /// May start the built-in program with this number (D78).
    Start(u8),
    /// A program this one started, lent `pages` of its memory. Never passed
    /// on: only the starter may wait for it (D77).
    Child { key: usize, pages: usize },
    /// May answer messages sent to this talking point (D80). Never passed
    /// on: a point has one server.
    Serve(u8),
    /// May send messages to a talking point, each stamped by the kernel
    /// with `badge`, which only the server chose (D81, D87).
    Talk { point: u8, badge: u64 },
    /// May read this disk, a block at a time (D84, D89): 0 the memory
    /// disk, 1 the machine's own disk: the SD card's data section on the
    /// Pi, the MiniOS partition on a PC (`disk`).
    Disk(u8),
    /// May read what is typed, and show text untagged (D94). The kernel
    /// gives it to the shell alone. Never passed on.
    // The hostile-test kernel starts no shell.
    #[cfg_attr(feature = "test-programs", allow(dead_code))]
    Keyboard,
    /// May list the programs that are running, without addresses (D97).
    #[cfg_attr(feature = "test-programs", allow(dead_code))]
    Programs,
}

impl Ticket {
    /// Whether a program may hand it to another (D74) or give it up.
    fn can_leave(&self) -> bool {
        !matches!(
            self,
            Ticket::Child { .. } | Ticket::Serve(_) | Ticket::Keyboard
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tickets([Option<Ticket>; SLOTS]);

impl Tickets {
    pub const fn none() -> Self {
        Self([None; SLOTS])
    }

    /// Tickets numbered from 0 in this order.
    pub fn of(list: &[Ticket]) -> Self {
        let mut tickets = Self::none();
        for (slot, &ticket) in tickets.0.iter_mut().zip(list) {
            *slot = Some(ticket);
        }
        tickets
    }

    /// The ticket a program means by `number`, if it holds one.
    pub fn get(&self, number: u64) -> Option<Ticket> {
        *self.0.get(usize::try_from(number).ok()?)?
    }

    /// Adds a ticket and returns its number, or `None` if the list is full.
    pub fn add(&mut self, ticket: Ticket) -> Option<u64> {
        let at = self.0.iter().position(Option::is_none)?;
        self.0[at] = Some(ticket);
        Some(at as u64)
    }

    pub fn remove(&mut self, number: u64) -> Option<Ticket> {
        self.0.get_mut(usize::try_from(number).ok()?)?.take()
    }

    /// Gives up a ticket at the program's request. Children, serve and
    /// keyboard tickets stay: the kernel still needs them.
    pub fn give_up(&mut self, number: u64) -> Option<Ticket> {
        if !self.get(number)?.can_leave() {
            return None;
        }
        self.remove(number)
    }

    /// The talking points this program serves.
    pub fn served(&self) -> impl Iterator<Item = u8> + '_ {
        self.0.iter().filter_map(|t| match t {
            Some(Ticket::Serve(point)) => Some(*point),
            _ => None,
        })
    }

    /// The tickets a new program gets: those whose numbers are set in
    /// `chosen`, numbered from 0 in the same order (D74). Refused if any
    /// chosen number is not a ticket this program holds, or is a child, a
    /// serve or a keyboard ticket (D75, D94).
    pub fn pass_on(&self, chosen: u64) -> Option<Self> {
        if chosen >> SLOTS != 0 {
            return None;
        }
        let mut given = Self::none();
        let mut next = given.0.iter_mut();
        for (number, slot) in self.0.iter().enumerate() {
            if chosen & (1 << number) == 0 {
                continue;
            }
            match slot {
                Some(ticket) if ticket.can_leave() => *next.next()? = Some(*ticket),
                _ => return None,
            }
        }
        Some(given)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD: Ticket = Ticket::Child { key: 7, pages: 3 };

    #[test]
    fn numbers_name_tickets_and_nothing_else() {
        let t = Tickets::of(&[Ticket::Print, Ticket::Start(4)]);
        assert_eq!(t.get(0), Some(Ticket::Print));
        assert_eq!(t.get(1), Some(Ticket::Start(4)));
        for forged in [2, 15, 16, 1 << 32, u64::MAX] {
            assert_eq!(t.get(forged), None, "{forged}");
        }
    }

    #[test]
    fn the_list_fills_up_and_frees_again() {
        let mut t = Tickets::none();
        for n in 0..SLOTS as u64 {
            assert_eq!(t.add(Ticket::Print), Some(n));
        }
        assert_eq!(t.add(Ticket::Print), None);
        assert_eq!(t.remove(5), Some(Ticket::Print));
        assert_eq!(t.remove(5), None);
        assert_eq!(t.remove(u64::MAX), None);
        assert_eq!(t.add(CHILD), Some(5));
        assert_eq!(t.get(5), Some(CHILD));
    }

    #[test]
    fn only_held_tickets_are_passed_on_and_never_children() {
        let mut t = Tickets::of(&[Ticket::Print, Ticket::Start(1), Ticket::Start(2)]);
        assert_eq!(t.pass_on(0), Some(Tickets::none()));
        assert_eq!(
            t.pass_on(0b101),
            Some(Tickets::of(&[Ticket::Print, Ticket::Start(2)]))
        );
        assert_eq!(t.pass_on(0b1000), None, "a ticket it does not hold");
        assert_eq!(t.pass_on(1 << SLOTS), None);
        assert_eq!(t.pass_on(u64::MAX), None);
        let child = t.add(CHILD).unwrap();
        assert_eq!(t.pass_on(1 << child), None, "a child");
        let given = t.pass_on(0b111).unwrap();
        assert_eq!(given.get(3), None);
    }

    const TALK: Ticket = Ticket::Talk { point: 2, badge: 9 };

    #[test]
    fn serve_tickets_stay_and_talk_tickets_travel() {
        let mut t = Tickets::of(&[Ticket::Serve(2), TALK, Ticket::Disk(0), CHILD]);
        assert_eq!(t.pass_on(0b1), None, "a point has one server");
        assert_eq!(
            t.pass_on(0b110),
            Some(Tickets::of(&[TALK, Ticket::Disk(0)]))
        );
        assert_eq!(t.served().collect::<Vec<_>>(), [2]);
        assert_eq!(t.give_up(0), None, "serve");
        assert_eq!(t.give_up(3), None, "child");
        assert_eq!(t.give_up(9), None, "empty");
        assert_eq!(t.give_up(u64::MAX), None);
        assert_eq!(t.give_up(1), Some(TALK));
        assert_eq!(t.get(1), None);
        assert_eq!(t.give_up(2), Some(Ticket::Disk(0)));
    }

    #[test]
    fn the_keyboard_stays_and_the_program_list_travels() {
        let mut t = Tickets::of(&[Ticket::Keyboard, Ticket::Programs, Ticket::Print]);
        assert_eq!(t.pass_on(0b001), None, "only the shell reads the keyboard");
        assert_eq!(t.pass_on(0b111), None);
        assert_eq!(
            t.pass_on(0b110),
            Some(Tickets::of(&[Ticket::Programs, Ticket::Print]))
        );
        assert_eq!(t.give_up(0), None);
        assert_eq!(t.give_up(1), Some(Ticket::Programs));
    }
}
