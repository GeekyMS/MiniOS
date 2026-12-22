//! The driver against a fake controller and card that can misbehave.
use super::*;

/// How a fake card behaves.
#[derive(Clone)]
struct Behaviour {
    present: bool,
    high_capacity: bool,
    /// Power-up answers that say "not ready yet" before the ready one.
    not_ready: u32,
    csd_version: u32,
    c_size: u32,
    address: u32,
    echo: Option<u32>,
    /// From this many commands on, the controller never says a command is
    /// done: a card that has gone silent.
    silent_after: Option<usize>,
    /// The controller always says it is busy.
    stuck: bool,
    /// Reads fail with a data error.
    data_error: bool,
    /// The card's answer to a read reports an error.
    read_status: u32,
    /// Every register read is random, from this seed.
    chaos: Option<u64>,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            present: true,
            high_capacity: true,
            not_ready: 3,
            csd_version: 1,
            // 4 GB.
            c_size: 8191,
            address: 0x4567,
            echo: None,
            silent_after: None,
            stuck: false,
            data_error: false,
            read_status: 0x900,
            chaos: None,
        }
    }
}

struct Fake {
    card: Behaviour,
    control1: u32,
    interrupt: u32,
    response: [u32; 4],
    data: Vec<u32>,
    app: bool,
    not_ready: u32,
    /// Every command word written, in order.
    commands: Vec<u32>,
    now: u64,
    tick: u64,
    gave_way: u64,
    random: u64,
}

impl Fake {
    fn new(card: Behaviour) -> Self {
        Self {
            not_ready: card.not_ready,
            random: card.chaos.unwrap_or(1) | 1,
            card,
            control1: 0,
            interrupt: 0,
            response: [0; 4],
            data: Vec::new(),
            app: false,
            commands: Vec::new(),
            now: 0,
            tick: 10,
            gave_way: 0,
        }
    }

    fn next_random(&mut self) -> u32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random as u32
    }

    fn indexes(&self) -> Vec<u32> {
        self.commands.iter().map(|c| c >> 24).collect()
    }

    fn run(&mut self, word: u32) {
        let index = word >> 24;
        let argument = self.response[0];
        self.commands.push(word);
        if self
            .card
            .silent_after
            .is_some_and(|n| self.commands.len() > n)
        {
            return;
        }
        // A command that expects no answer completes with or without a card.
        if !self.card.present && word & (0b11 << 16) != 0 {
            self.interrupt |= COMMAND_TIMEOUT | (1 << 15);
            return;
        }
        let app = core::mem::take(&mut self.app);
        self.response = [0; 4];
        match (index, app) {
            (0, _) => {}
            (8, _) => self.response[0] = self.card.echo.unwrap_or(argument & 0xfff),
            (55, _) => {
                self.app = true;
                self.response[0] = 1 << 5;
            }
            (41, true) => {
                self.response[0] = if self.not_ready > 0 {
                    self.not_ready -= 1;
                    0x00ff_8000
                } else {
                    let modern = if self.card.high_capacity {
                        OCR_MODERN
                    } else {
                        0
                    };
                    OCR_READY | modern | 0x00ff_8000
                };
            }
            (2, _) => self.response = [1, 2, 3, 4],
            (3, _) => self.response[0] = self.card.address << 16,
            (9, _) => {
                self.response[3] = self.card.csd_version << 22;
                self.response[1] = self.card.c_size << 8;
            }
            (7, _) => self.response[0] = 0x700,
            (17, _) if self.card.data_error => {
                self.interrupt |= DONE | (1 << 21) | (1 << 15);
                return;
            }
            (17, _) => {
                self.response[0] = self.card.read_status;
                // Each word says which block and which word it is.
                self.data = (0..128).map(|w| (argument << 8) | w).collect();
                self.data.reverse();
                self.interrupt |= READ_READY | TRANSFER_DONE;
            }
            _ => {
                self.interrupt |= COMMAND_TIMEOUT | (1 << 15);
                return;
            }
        }
        self.interrupt |= DONE;
    }
}

impl Host for Fake {
    fn read(&mut self, register: Reg) -> u32 {
        if self.card.chaos.is_some() {
            return self.next_random();
        }
        match register {
            Reg::Control1 => {
                let stable = if self.control1 & CLOCK_INTERNAL != 0 {
                    CLOCK_STABLE
                } else {
                    0
                };
                self.control1 | stable
            }
            Reg::Status if self.card.stuck => COMMAND_BUSY | DATA_BUSY,
            Reg::Status => 0,
            Reg::Interrupt => self.interrupt,
            Reg::Response0 => self.response[0],
            Reg::Response1 => self.response[1],
            Reg::Response2 => self.response[2],
            Reg::Response3 => self.response[3],
            Reg::Data => self.data.pop().unwrap_or(0),
            _ => 0,
        }
    }

    fn write(&mut self, register: Reg, value: u32) {
        match register {
            // Resets finish at once.
            Reg::Control1 => self.control1 = value & !(RESET_ALL | RESET_LINES),
            Reg::Interrupt => self.interrupt &= !value,
            // The argument waits in `response[0]` until the command runs.
            Reg::Argument => self.response[0] = value,
            Reg::Command => self.run(value),
            _ => {}
        }
    }

    fn now_us(&mut self) -> u64 {
        self.now += self.tick;
        self.now
    }

    fn give_way(&mut self) {
        self.gave_way += 1;
    }
}

fn no_dma(fake: &Fake) {
    assert!(
        fake.commands.iter().all(|c| c & 1 == 0),
        "DMA was turned on"
    );
}

#[test]
fn a_good_card_starts_and_reads() {
    let mut fake = Fake::new(Behaviour::default());
    let card = init(&mut fake).unwrap();
    assert_eq!(card.blocks, 8192 * 1024);
    assert_eq!(
        fake.indexes(),
        [0, 8, 55, 41, 55, 41, 55, 41, 55, 41, 2, 3, 9, 7]
    );
    // It waited for power-up by letting others run, not by spinning.
    assert!(fake.gave_way >= 3);
    let mut block = [0; BLOCK];
    read_block(&mut fake, &card, 1234, &mut block).unwrap();
    assert_eq!(fake.commands.last().unwrap() >> 24, 17);
    assert_eq!(block[..4], ((1234 << 8) as u32).to_le_bytes());
    assert_eq!(block[508..], ((1234 << 8 | 127) as u32).to_le_bytes());
    no_dma(&fake);
}

#[test]
fn no_card_is_reported_and_nothing_hangs() {
    let mut fake = Fake::new(Behaviour {
        present: false,
        ..Behaviour::default()
    });
    assert_eq!(init(&mut fake), Err(SdError::NoCard));
    assert!(fake.now < STEP_US * 10);
}

#[test]
fn old_cards_are_refused() {
    let mut fake = Fake::new(Behaviour {
        high_capacity: false,
        ..Behaviour::default()
    });
    assert_eq!(init(&mut fake), Err(SdError::OldCard));
}

#[test]
fn a_card_that_never_powers_up_is_given_up_on() {
    let mut fake = Fake::new(Behaviour {
        not_ready: u32::MAX,
        ..Behaviour::default()
    });
    assert_eq!(init(&mut fake), Err(SdError::Timeout(Step::PowerUp)));
    assert!(fake.now <= POWER_UP_US + STEP_US * 4);
}

#[test]
fn a_card_that_goes_silent_is_given_up_on() {
    for after in 0..14 {
        let mut fake = Fake::new(Behaviour {
            silent_after: Some(after),
            ..Behaviour::default()
        });
        assert_eq!(init(&mut fake), Err(SdError::Timeout(Step::Command)));
        assert!(fake.gave_way > 0);
    }
    // And in the middle of a read.
    let mut fake = Fake::new(Behaviour::default());
    let card = init(&mut fake).unwrap();
    fake.card.silent_after = Some(fake.commands.len());
    let start = fake.now;
    let result = read_block(&mut fake, &card, 0, &mut [0; BLOCK]);
    assert_eq!(result, Err(SdError::Timeout(Step::Command)));
    assert!(fake.now - start <= STEP_US * 3);
}

#[test]
fn a_controller_stuck_busy_is_given_up_on() {
    let mut fake = Fake::new(Behaviour {
        stuck: true,
        ..Behaviour::default()
    });
    assert_eq!(init(&mut fake), Err(SdError::Timeout(Step::Command)));
}

#[test]
fn answers_that_make_no_sense_are_refused() {
    let cases = [
        Behaviour {
            echo: Some(0x155),
            ..Behaviour::default()
        },
        Behaviour {
            address: 0,
            ..Behaviour::default()
        },
        Behaviour {
            csd_version: 0,
            ..Behaviour::default()
        },
        Behaviour {
            csd_version: 2,
            ..Behaviour::default()
        },
    ];
    for card in cases {
        assert_eq!(init(&mut Fake::new(card)), Err(SdError::BadAnswer));
    }
}

#[test]
fn blocks_past_the_end_are_refused_without_asking_the_card() {
    let mut fake = Fake::new(Behaviour {
        c_size: 0,
        ..Behaviour::default()
    });
    let card = init(&mut fake).unwrap();
    assert_eq!(card.blocks, 1024);
    let sent = fake.commands.len();
    for block in [1024, 1025, u64::from(u32::MAX), u64::MAX] {
        let result = read_block(&mut fake, &card, block, &mut [0; BLOCK]);
        assert_eq!(result, Err(SdError::OutOfRange));
    }
    assert_eq!(fake.commands.len(), sent);
    assert!(read_block(&mut fake, &card, 1023, &mut [0; BLOCK]).is_ok());
}

#[test]
fn read_errors_are_reported_and_the_next_read_works() {
    let mut fake = Fake::new(Behaviour::default());
    let card = init(&mut fake).unwrap();
    fake.card.data_error = true;
    let result = read_block(&mut fake, &card, 5, &mut [0; BLOCK]);
    assert!(matches!(result, Err(SdError::Failed(_))));
    fake.card.data_error = false;
    fake.card.read_status = 1 << 31;
    let result = read_block(&mut fake, &card, 5, &mut [0; BLOCK]);
    assert_eq!(result, Err(SdError::Failed(1 << 31)));
    fake.card.read_status = 0x900;
    assert!(read_block(&mut fake, &card, 5, &mut [0; BLOCK]).is_ok());
    no_dma(&fake);
}

#[test]
fn a_controller_answering_garbage_never_hangs_or_crashes() {
    for seed in 1..3_000 {
        let mut fake = Fake::new(Behaviour {
            chaos: Some(seed),
            ..Behaviour::default()
        });
        fake.tick = 1000;
        if let Ok(card) = init(&mut fake) {
            let _ = read_block(&mut fake, &card, seed % 4096, &mut [0; BLOCK]);
        }
        assert!(fake.now < POWER_UP_US * 4, "seed {seed} ran too long");
        no_dma(&fake);
    }
}
