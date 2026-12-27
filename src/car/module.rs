//! The connection to one control unit of a car: its addresses, its diagnostic session, and when to
//! stop asking it.

use super::GIVE_UP_AFTER;
use super::command::AtCommand;
use super::config::{Config, start};
use super::elm::Elm;
use super::error::ElmError;
use super::guard::Request;
use crate::common::{Source, ZoneId};
use crate::knowledge::{CanId, Module};
use crate::link::Transport;
use std::time::{Duration, Instant};

/// Requests for the extended session on one connection: the first, and two
/// more for a module that fell back to the default one.
const SESSION_REQUESTS: u8 = 3;

/// A module leaves the extended session after five seconds without a request.
/// Renew it with a second to spare.
const SESSION_LIMIT: Duration = Duration::from_secs(4);

/// The address every standard unit listens to, and the one the engine unit answers on.
const EVERY_UNIT: CanId = CanId::standard(0x7DF);
pub const ENGINE: CanId = CanId::standard(0x7E8);

/// What one module said for one request or identifier.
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
    pub extended: bool,
    /// Why the module may not be back in its default session.
    pub cleanup: Option<String>,
    pub notes: Vec<String>,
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
            | ElmError::Empty
            | ElmError::BufferFull
    )
}

pub struct Session<'a, T: Transport + ?Sized = dyn Transport> {
    config: &'a Config,
    module: &'a Module,
    source: Source,
    pub(super) elm: Elm<T>,
    tx: CanId,
    pub(super) rx: CanId,
    pub(super) extended: bool,
    /// When the last request the module answered was sent. Its five seconds
    /// run from no later than that, however late the answer was read.
    heard: Instant,
    session_requests: u8,
    answered: bool,
    silent: u32,
    /// Why nothing more is asked.
    stopped: Option<String>,
    last_error: Option<ElmError>,
    pub notes: Vec<String>,
}

impl<'a, T: Transport + ?Sized> Session<'a, T> {
    pub fn open(
        config: &'a Config,
        transport: Box<T>,
        module: &'a Module,
    ) -> Result<Session<'a, T>, String> {
        let (tx, rx) = (module.tx, module.rx);
        let (mut elm, _) = start(transport)?;
        let mut commands = Vec::new();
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
            AtCommand::FlowControlData,
            AtCommand::FlowControlOn,
            AtCommand::FixedTiming,
            AtCommand::LongTimeout,
        ]);
        for command in commands {
            elm.configure(command).map_err(|e| e.to_string())?;
        }
        let source = elm.source();
        Ok(Session {
            config,
            module,
            source,
            elm,
            tx,
            rx,
            extended: false,
            heard: Instant::now(),
            session_requests: 0,
            answered: false,
            silent: 0,
            stopped: None,
            last_error: None,
            notes: config.notes(source),
        })
    }

    pub(super) fn ask(&mut self, request: &Request) -> Result<Vec<u8>, ElmError> {
        let sent = Instant::now();
        let reply = self.elm.request_from(self.rx, request);
        if !reply.as_ref().is_err_and(nothing_from_module) {
            self.heard = sent;
        }
        reply
    }

    /// Opens the extended session again if the module may have left it.
    fn keep_session(&mut self) -> Result<(), String> {
        if !self.extended || self.heard.elapsed() < SESSION_LIMIT {
            return Ok(());
        }
        match self.ask(&Request::extended_session()) {
            Ok(_) => Ok(()),
            Err(e) => {
                // A plain refusal is certain; anything else is not.
                if !matches!(e, ElmError::Negative(_)) {
                    self.elm.abandon(&e);
                }
                Err(format!("the extended session could not be kept: {e}"))
            }
        }
    }

    /// One request, in the default session unless the module refuses it there.
    /// Gives the session used and the positive reply.
    pub fn request(
        &mut self,
        request: &Request,
    ) -> (Option<&'static str>, Result<Vec<u8>, Unread>) {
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
        let mut reply = self.ask(request);
        // A refusal does not say what it refuses. Right after silence it may be
        // the late answer to the request before, so it is asked again.
        if self.silent > 0 && matches!(reply, Err(ElmError::Negative(_))) {
            reply = self.ask(request);
        }
        if self.extended_may_help(&reply) && self.open_extended() {
            reply = self.ask(request);
        }
        let session = if self.extended { "extended" } else { "default" };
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
                true => self.config.explain_later(self.source, &e),
                false => self.config.explain(self.source, &e),
            },
            error: Some(e),
        });
        (Some(session), reply)
    }

    /// Whether a refusal is one the extended session may lift. Never on a
    /// safety module: its refusal stands.
    fn extended_may_help(&self, reply: &Result<Vec<u8>, ElmError>) -> bool {
        if self.module.safety {
            return false;
        }
        match reply {
            Err(ElmError::Negative(0x22 | 0x31 | 0x33)) => self.session_requests == 0,
            // "not in this session": also from a module that fell back.
            Err(ElmError::Negative(0x7E | 0x7F)) => {
                let fell_back = self.extended && self.session_requests < SESSION_REQUESTS;
                self.session_requests == 0 || fell_back
            }
            _ => false,
        }
    }

    /// Asks for the extended session. True when the module is in it.
    fn open_extended(&mut self) -> bool {
        self.session_requests = self.session_requests.saturating_add(1);
        if self.extended {
            self.notes
                .push("the module left the extended session; it was asked for again".into());
        }
        match self.ask(&Request::extended_session()) {
            Ok(_) => {
                self.extended = true;
                self.stopped = self.keep_session().err();
                self.stopped.is_none()
            }
            Err(e @ ElmError::Negative(_)) => {
                self.notes
                    .push(format!("the extended session was not opened: {e}"));
                false
            }
            Err(e) => {
                let unknown = format!("it is not known whether the session opened: {e}");
                self.notes.push(unknown.clone());
                self.stopped = Some(unknown);
                self.elm.abandon(&e);
                false
            }
        }
    }

    pub fn read(&mut self, did: ZoneId) -> Raw {
        let (session, reply) = self.request(&Request::read_identifier(did));
        Raw {
            did,
            session,
            data: reply.and_then(|message| {
                // the service and the identifier come before the data
                let data = message.get(3..).map(<[u8]>::to_vec);
                data.ok_or_else(|| Unread {
                    reason: ElmError::Truncated.to_string(),
                    error: Some(ElmError::Truncated),
                })
            }),
        }
    }

    /// One live value of the engine unit, asked for in between. The adapter is set back to this
    /// module after it.
    pub fn engine_value(&mut self, pid: u8) -> Result<Vec<u8>, ElmError> {
        self.address(EVERY_UNIT, ENGINE)?;
        let reply = self.elm.request_from(ENGINE, &Request::current_data(pid));
        self.address(self.tx, self.rx)?;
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

    /// Closes and gives the reason for reading nothing, with what went wrong
    /// on the way out.
    pub fn give_up(self, reason: String) -> String {
        match self.close() {
            Err(silent) => silent,
            Ok(closed) => match closed.cleanup {
                Some(cleanup) => format!("{reason}; {cleanup}"),
                None => reason,
            },
        }
    }

    /// Leaves the module as it was found; it would also fall back by itself.
    /// A module that never answered is an error.
    pub fn close(mut self) -> Result<Closed, String> {
        let mut cleanup = None;
        if self.extended
            && let Err(e) = self.ask(&Request::default_session())
        {
            let text = format!("the return to the default session is not confirmed: {e}");
            // Nothing more is asked on this connection. The module falls back by itself in five seconds.
            self.elm.abandon(&e);
            self.notes.push(text.clone());
            cleanup = Some(text);
        }
        if !self.answered {
            let error = self.last_error.unwrap_or(ElmError::NoData);
            let mut text = format!(
                "module {} did not answer: {}",
                self.module.name,
                self.config.explain(self.source, &error)
            );
            if let Some(cleanup) = cleanup {
                text = format!("{text}; {cleanup}");
            }
            return Err(text);
        }
        Ok(Closed {
            source: self.source,
            extended: self.extended,
            cleanup,
            notes: self.notes,
        })
    }
}
