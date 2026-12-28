//! The connection to one control unit of a car: its addresses, its diagnostic session, and when to
//! stop asking it.

use super::GIVE_UP_AFTER;
use super::command::AtCommand;
use super::config::{Config, start_in};
use super::elm::Elm;
use super::error::ElmError;
use super::guard::Request;
use super::memory::Memory;
use super::stray::{Stray, answered_again};
use crate::common::{Instant, Source, ZoneId};
use crate::knowledge::{CanId, Module};
use crate::link::Transport;

/// The address every standard unit listens to, and the one the engine unit answers on.
const EVERY_UNIT: CanId = CanId::standard(0x7DF);
pub const ENGINE: CanId = CanId::standard(0x7E8);

/// The vehicle number (VIN) in ISO 14229, and how many characters every one has (ISO 3779).
const VEHICLE_NUMBER: ZoneId = 0xF190;
const VEHICLE_NUMBER_LENGTH: usize = 17;

/// What one module said for one request or identifier.
#[derive(Clone)]
pub struct Raw {
    pub did: ZoneId,
    pub session: Option<&'static str>,
    pub data: Result<Vec<u8>, Unread>,
}

/// Why there is no data.
#[derive(Clone, Debug)]
pub struct Unread {
    /// In words, with likely causes.
    pub reason: String,
    /// What happened to the request. `None` when it was not sent.
    pub error: Option<ElmError>,
}

/// How a module was left.
pub struct Closed {
    pub source: Source,
    extended: bool,
    /// Why the module may not be back in its default session.
    pub cleanup: Option<String>,
    /// Why nothing at all came from it.
    pub silent: Option<String>,
    /// What the adapter or the connection reported behind the last answer. It may be about any of them.
    pub ended: Option<String>,
    pub notes: Vec<String>,
    /// What the whole command heard by then that was not taken as an answer.
    pub strays: Vec<Stray>,
}

impl Closed {
    /// "extended" if the module had to be asked for it.
    pub fn session(&self) -> &'static str {
        session_word(self.extended)
    }

    /// What went wrong on the way out.
    pub fn doubt(&self) -> Option<String> {
        let all = [&self.ended, &self.cleanup].into_iter().flatten();
        all.cloned().reduce(|one, other| format!("{one}; {other}"))
    }

    /// A reason for reading nothing, with that.
    pub fn after(&self, reason: String) -> String {
        match self.doubt() {
            Some(doubt) => format!("{reason}; {doubt}"),
            None => reason,
        }
    }
}

/// Why what was read of an identifier is not believed after all: the module gave another answer later.
pub fn taken_back(strays: &[Stray], module: &Module, did: ZoneId) -> Option<Unread> {
    let again = answered_again(strays, &Request::read_identifier(did), module.rx);
    again.then(|| ElmError::Contradicted.into())
}

/// How results name the two sessions.
fn session_word(extended: bool) -> &'static str {
    match extended {
        true => "extended",
        false => "default",
    }
}

impl From<ElmError> for Unread {
    fn from(error: ElmError) -> Unread {
        Unread {
            reason: error.to_string(),
            error: Some(error),
        }
    }
}

/// Whoever talks to the adapter next may send to a unit without meaning to.
const ADDRESS_LEFT: &str = "the adapter may still use the unit's address";

/// Why the adapter could not be set up for a module.
fn not_set_up(command: AtCommand, error: &ElmError) -> String {
    match (command, error) {
        (AtCommand::ExtendedAddress(_), ElmError::Unsupported(_)) => format!(
            "this adapter cannot reach single control units that have an address byte, so the car was not \
             asked: {error}. An ELM327 of version 1.4 or newer can. Standard fault codes and live values \
             still work, without a module"
        ),
        // Every answer is checked for its sender, so this is not about a wrong one: it is about a
        // module that seems silent, and about a request that is sent for nothing.
        (AtCommand::ReceiveFilter(_), ElmError::Unsupported(_)) => format!(
            "{error}. It tells the adapter which control unit to listen to. Without it the adapter may \
             show nothing of this module, or everything on the bus, so the module was not asked. \
             Status, fault codes and live values of standard OBD do not need it"
        ),
        _ => error.to_string(),
    }
}

/// Whether the error means that nothing at all came back from the module.
/// A damaged or refusing reply is still a reply.
fn nothing_from_module(error: &ElmError) -> bool {
    !matches!(
        error,
        ElmError::Negative(_)
            | ElmError::Pending
            | ElmError::Truncated
            | ElmError::Garbled
            | ElmError::Mismatch
            | ElmError::Unaddressed
            | ElmError::Empty
            | ElmError::Contradicted
            | ElmError::Unsettled
            | ElmError::BufferFull
    )
}

pub struct Session<'a, T: Transport + ?Sized = dyn Transport> {
    pub(super) config: &'a Config,
    pub(super) module: &'a Module,
    source: Source,
    pub(super) elm: Elm<T>,
    tx: CanId,
    pub(super) rx: CanId,
    pub(super) extended: bool,
    /// Why it is not known whether the module is in the extended session: it was asked for, and no clear
    /// answer came.
    pub(super) unsure: Option<String>,
    /// When the last request the module answered was sent. Its five seconds
    /// run from no later than that, however late the answer was read.
    pub(super) heard: Instant,
    pub(super) session_requests: u8,
    answered: bool,
    /// How much the command had heard out of turn before this conversation.
    earlier: usize,
    silent: u32,
    /// Why nothing more is asked.
    pub(super) stopped: Option<String>,
    last_error: Option<ElmError>,
    ended: Option<String>,
    pub notes: Vec<String>,
}

impl<'a, T: Transport + ?Sized> Session<'a, T> {
    pub fn open(
        config: &'a Config,
        transport: Box<T>,
        module: &'a Module,
    ) -> Result<Session<'a, T>, String> {
        Session::open_in(config, transport, module, &Memory::default())
    }

    /// The same for one of several conversations of a command, which share a memory.
    pub fn open_in(
        config: &'a Config,
        transport: Box<T>,
        module: &'a Module,
        memory: &Memory,
    ) -> Result<Session<'a, T>, String> {
        let (tx, rx) = (module.tx, module.rx);
        let (mut elm, _) = start_in(transport, memory)?;
        elm.module = Some(rx);
        if module.address.is_some() {
            memory.add_addressed(rx);
            elm.shape.known.insert(rx);
        }
        let mut commands = Vec::new();
        // First, so that an adapter that cannot do it is found before anything else is set.
        commands.extend(module.address.map(AtCommand::ExtendedAddress));
        if tx.is_extended() {
            commands.extend([
                AtCommand::ProtocolCan500Extended,
                AtCommand::Header(tx),
                AtCommand::CanPriority(tx),
            ]);
        } else {
            commands.push(AtCommand::Header(tx));
        }
        commands.extend([
            AtCommand::ReceiveFilter(rx),
            AtCommand::FlowControlHeader(tx),
            module
                .address
                .map_or(AtCommand::FlowControlData, AtCommand::FlowControlDataTo),
            AtCommand::FlowControlOn,
        ]);
        // Not after a clear no to it.
        let left_on = |why: String, refused: bool| match module.address.is_some() && !refused {
            true => format!("{why}; {ADDRESS_LEFT}"),
            false => why,
        };
        for command in commands {
            elm.configure(command).map_err(|e| {
                let address = matches!(command, AtCommand::ExtendedAddress(_));
                // Half a yes ends the connection for another reason.
                let no = ElmError::UnknownCommand.to_string();
                let refused = address && elm.lost() == Some(no.as_str());
                left_on(not_set_up(command, &e), refused)
            })?;
        }
        elm.wait_longer()
            .map_err(|e| left_on(e.to_string(), false))?;
        let source = elm.source();
        let heard = memory.heard();
        let notes = [config.notes(source), heard.notes].concat();
        Ok(Session {
            config,
            module,
            source,
            elm,
            tx,
            rx,
            extended: false,
            unsure: None,
            heard: Instant::now(),
            session_requests: 0,
            answered: false,
            earlier: heard.strays.len(),
            silent: 0,
            stopped: None,
            last_error: None,
            ended: None,
            notes,
        })
    }

    pub(super) fn is_safety(&self) -> bool {
        self.module.safety
    }

    /// Asks within the question that was begun. A safety module is asked once: only for its list of codes is
    /// there a second time, and that has rules of its own.
    pub(super) fn ask(&mut self, request: &Request) -> Result<Vec<u8>, ElmError> {
        let sent = Instant::now();
        let reply = self.elm.ask_one(self.rx, request, !self.module.safety);
        if !reply.as_ref().is_err_and(nothing_from_module) {
            self.heard = sent;
        }
        reply
    }

    /// The session the module was last asked in.
    fn session(&self) -> &'static str {
        session_word(self.extended)
    }

    /// One request, in the default session unless the module refuses it there and a person allowed the
    /// extended one.
    /// Gives the session used and the positive reply.
    pub fn request(
        &mut self,
        request: &Request,
    ) -> (Option<&'static str>, Result<Vec<u8>, Unread>) {
        // Whatever makes it ask again below draws on one limit.
        self.elm.begin();
        if self.stopped.is_none() {
            self.stopped = self.keep_session().err();
        }
        if let Some(reason) = &self.stopped {
            let reason = format!("not tried: {reason}");
            return (
                None,
                Err(Unread {
                    reason,
                    error: None,
                }),
            );
        }
        let before = self.elm.requests();
        let mut reply = self.ask(request);
        // A refusal does not say what it refuses. Right after silence it may be
        // the late answer to the request before, so it is asked again.
        let refused = matches!(reply, Err(ElmError::Negative(_)));
        if self.silent > 0 && refused && !self.module.safety && self.elm.may_go_on() {
            reply = self.ask(request);
        }
        if self.extended_may_help(&reply) && self.elm.may_go_on() && self.open_extended() {
            reply = self.ask(request);
        }
        let session = self.session();
        if reply.as_ref().is_err_and(nothing_from_module) {
            self.silent = self.silent.saturating_add(1);
        } else {
            self.answered = true;
            self.silent = 0;
        }
        if let Err(e) = &reply {
            self.last_error = Some(e.clone());
            if e.is_fatal() {
                self.stopped.get_or_insert_with(|| e.to_string());
            } else if self.silent >= GIVE_UP_AFTER {
                self.stopped = Some(format!("{GIVE_UP_AFTER} requests in a row got no answer"));
            }
        }
        // A module that has answered is powered and wired, so silence now is about this request.
        let reply = reply.map_err(|e| Unread {
            reason: match self.answered {
                // How it was left says so.
                true if self.unsure.is_some() => e.to_string(),
                true => {
                    let about = self.config.about_session(self.module, self.extended, &e);
                    self.config.explain_later(self.source, &e) + &about
                }
                false => self.config.explain_module(self.module, self.source, &e),
            },
            error: (self.elm.requests() > before).then_some(e),
        });
        (Some(session), reply)
    }

    pub fn read(&mut self, did: ZoneId) -> Raw {
        let (session, reply) = self.request(&Request::read_identifier(did));
        Raw {
            did,
            session,
            data: reply.and_then(|message| {
                // the service and the identifier come before the data
                let data = message.get(3..).ok_or(ElmError::Truncated)?;
                if did == VEHICLE_NUMBER && data.len() < VEHICLE_NUMBER_LENGTH {
                    return Err(Unread {
                        reason: format!(
                            "only {} of the {VEHICLE_NUMBER_LENGTH} characters of a vehicle number \
                             (VIN) came",
                            data.len()
                        ),
                        error: Some(ElmError::Truncated),
                    });
                }
                Ok(data.to_vec())
            }),
        }
    }

    /// One live value of the engine unit, asked for in between. The adapter is set back to this
    /// module after it.
    ///
    /// An address byte is off for the standard question: an adapter that was left with it on sent
    /// later standard questions to the wrong unit
    /// (<https://github.com/meatpiHQ/meatpi-components/blob/69c6f5b28b4e4a448ca77fca4e455b1971663a86/components/autopid/README.md?plain=1#L674-L690>).
    /// A setting that the adapter does not confirm ends the connection.
    pub fn engine_value(&mut self, pid: u8) -> Result<Vec<u8>, ElmError> {
        if self.module.address.is_some() {
            self.elm.configure(AtCommand::ExtendedAddressOff)?;
        }
        self.address(EVERY_UNIT, ENGINE)?;
        let reply = self.elm.request_from(ENGINE, &Request::current_data(pid));
        self.address(self.tx, self.rx)?;
        if let Some(address) = self.module.address {
            self.elm.configure(AtCommand::ExtendedAddress(address))?;
        }
        let data = |message: Vec<u8>| message.get(2..).map(<[u8]>::to_vec);
        data(reply?).ok_or(ElmError::Truncated)
    }

    fn address(&mut self, to: CanId, from: CanId) -> Result<(), ElmError> {
        self.elm.configure(AtCommand::Header(to))?;
        self.elm.configure(AtCommand::ReceiveFilter(from))
    }

    /// The supply voltage as the adapter measures it.
    pub fn voltage(&mut self) -> Result<f64, ElmError> {
        self.elm.voltage()
    }

    /// Listens behind the last answer, for a conversation that may go on: what comes late would otherwise
    /// be left out.
    pub fn listen(&mut self) {
        let ended = self.elm.end();
        self.ended = self.ended.take().or(ended);
    }

    /// Closes and gives the reason for reading nothing. That the module said nothing at all comes first.
    pub fn give_up(self, reason: String) -> String {
        let closed = self.leave();
        closed.after(closed.silent.clone().unwrap_or(reason))
    }

    /// [`Session::leave`], and a module that never said anything is an error.
    pub fn close(self) -> Result<Closed, String> {
        let closed = self.leave();
        match &closed.silent {
            None => Ok(closed),
            Some(silent) => Err(closed.after(silent.clone())),
        }
    }

    /// Leaves the module as it was found; it would also fall back by itself.
    pub fn leave(mut self) -> Closed {
        let mut cleanup = self.unsure.take();
        self.elm.begin();
        if self.extended
            && let Err(e) = self.ask(&Request::default_session())
        {
            let text = format!("the return to the default session is not confirmed: {e}");
            // Nothing more is asked on this connection. The module falls back by itself in five seconds.
            self.elm.abandon(&e);
            self.notes.push(text.clone());
            cleanup = Some(text);
        }
        // Before the last setting, so that what comes late does not run into that.
        self.listen();
        // On a connection that is given up this sends nothing and says why.
        if self.module.address.is_some()
            && let Err(e) = self.elm.configure(AtCommand::ExtendedAddressOff)
        {
            let text = format!("{ADDRESS_LEFT}: {e}");
            self.notes.push(text.clone());
            cleanup = Some(cleanup.map_or(text.clone(), |before| format!("{before}; {text}")));
        }
        self.listen();
        self.notes.extend(self.ended.clone());
        let strays = self.elm.memory.heard().strays;
        // What came too late to be an answer is something too.
        let mut late = strays.iter().skip(self.earlier);
        let spoke = self.answered || late.any(|stray| stray.from() == Some(self.rx));
        let error = self.last_error.unwrap_or(ElmError::NoData);
        let silent = (!spoke).then(|| {
            format!(
                "module {} did not answer: {}",
                self.module.name,
                self.config.explain_module(self.module, self.source, &error)
            )
        });
        Closed {
            strays,
            source: self.source,
            extended: self.extended,
            cleanup,
            silent,
            ended: self.ended,
            notes: self.notes,
        }
    }
}
