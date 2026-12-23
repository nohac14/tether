//! Firewall approval is local, revision-bound and independent of automatic start.
//! The only elevated program is system Windows PowerShell running the embedded
//! operation. No paths, labels or commands cross the webview boundary.
use super::{StartMode, StartRequest};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::num::NonZeroU32;
use std::time::{Duration, Instant};
use tether_network::interfaces::Interface;

mod native;

const DEADLINE: Duration = Duration::from_secs(90);
pub(super) const FAILED: &str =
    "Windows could not verify firewall access. Check your network or ask your administrator.";
pub(super) const CLEANUP: &str =
    "Could not confirm firewall cleanup. Check Tether rules in Windows Firewall.";
const CANCELLED: &str = "Firewall setup was cancelled. No listener started.";

struct Scope {
    ip: IpAddr,
    subnet: IpAddr,
    prefix: u8,
    adapter: NonZeroU32,
}

impl Scope {
    fn new(record: &Interface, ip: IpAddr) -> Option<Self> {
        let prefix = record
            .addresses()
            .iter()
            .find(|a| a.address() == ip && a.is_usable())?
            .prefix_len();
        let (subnet, adapter) = match ip {
            IpAddr::V4(addr) => (
                IpAddr::V4(Ipv4Addr::from(
                    u32::from(addr) & (u32::MAX << (32 - prefix)),
                )),
                record.indexes().ipv4?,
            ),
            IpAddr::V6(addr) => (
                IpAddr::V6(Ipv6Addr::from(
                    u128::from(addr) & (u128::MAX << (128 - prefix)),
                )),
                record.indexes().ipv6?,
            ),
        };
        Some(Self {
            ip,
            subnet,
            prefix,
            adapter,
        })
    }

    fn parameters(&self, request: StartRequest, repair: bool, nonce: u128) -> String {
        let profile = if request.mode == StartMode::TrustForSession {
            "Public"
        } else {
            "Private"
        };
        // Only typed integers, enum literals and canonical numeric IP addresses.
        format!(
            r#"-NoLogo -NoProfile -NonInteractive -Command "& {{ {} }} {} '{}' '{}' {} {} {} '{}' {} '{nonce:032x}'""#,
            include_str!("firewall.ps1"),
            std::process::id(),
            self.ip,
            self.subnet,
            self.prefix,
            self.adapter,
            request.port,
            profile,
            u8::from(repair)
        )
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Stage {
    Waiting,
    Binding,
    Listening,
    Closing,
}

pub(super) struct Setup {
    pub request: StartRequest,
    stage: Stage,
    deadline: Instant,
    worker: native::Worker,
}

pub(super) enum Update {
    Wait,
    Start(StartRequest),
    Repair(StartRequest),
    Done,
    Failed(&'static str),
}

impl Setup {
    pub fn begin(
        request: StartRequest,
        record: &Interface,
        ip: IpAddr,
        repair: bool,
        now: Instant,
    ) -> Result<Self, &'static str> {
        let scope = Scope::new(record, ip).ok_or(FAILED)?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| FAILED)?;
        let nonce = u128::from_ne_bytes(bytes);
        Ok(Self {
            request,
            stage: Stage::Waiting,
            deadline: now + DEADLINE,
            worker: native::Worker::begin(scope.parameters(request, repair, nonce), nonce)?,
        })
    }

    pub fn waiting(&self) -> bool {
        self.stage == Stage::Waiting
    }
    pub fn closing(&self) -> bool {
        self.stage == Stage::Closing
    }

    pub fn cancel(&mut self, now: Instant) {
        if !self.closing() {
            self.worker.cancel();
            self.stage = Stage::Closing;
            self.deadline = now + Duration::from_secs(15);
        }
    }

    pub fn bound(&mut self) -> Result<(), &'static str> {
        if self.stage != Stage::Binding {
            return Err(FAILED);
        }
        self.worker.commit()?;
        self.stage = Stage::Listening;
        Ok(())
    }

    pub fn poll(&mut self, now: Instant) -> Update {
        let result = self.worker.finished();
        self.advance(now, result, self.worker.ready())
    }

    fn advance(
        &mut self,
        now: Instant,
        result: Option<Result<u32, &'static str>>,
        ready: bool,
    ) -> Update {
        if let Some(result) = result {
            return match result {
                Ok(24) => Update::Failed(CLEANUP),
                Ok(0 | 21..=23) | Err(CANCELLED) if self.closing() => Update::Done,
                _ if self.closing() => Update::Failed(CLEANUP),
                Ok(0)
                    if self.stage == Stage::Listening
                        && self.request.mode != StartMode::TrustForSession =>
                {
                    Update::Done
                }
                Ok(21) if self.waiting() => Update::Repair(self.request),
                Ok(22) => Update::Failed(
                    "An existing firewall rule or administrator policy blocks access. Contact your administrator.",
                ),
                Err(message) => Update::Failed(message),
                _ => Update::Failed(FAILED),
            };
        }
        if now >= self.deadline && self.stage != Stage::Listening {
            return Update::Failed(if self.closing() {
                CLEANUP
            } else {
                "Firewall setup timed out. Try again."
            });
        }
        if self.waiting() && ready {
            self.stage = Stage::Binding;
            return Update::Start(self.request);
        }
        Update::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_test::tests::adapter;
    use tether_network::interfaces::{InterfaceKind, NetworkProfile};

    fn fixture(mode: StartMode, now: Instant) -> Setup {
        Setup {
            request: StartRequest {
                revision: 4,
                index: 1,
                port: 54321,
                mode,
            },
            deadline: now + DEADLINE,
            worker: native::Worker::inert(),
            stage: Stage::Waiting,
        }
    }

    #[test]
    fn only_a_live_ready_operation_can_start_once_and_repair_needs_fresh_consent() {
        let now = Instant::now();
        let mut setup = fixture(StartMode::Manual, now);
        assert!(setup.bound().is_err());
        assert!(matches!(setup.advance(now, None, false), Update::Wait));
        assert!(
            matches!(setup.advance(now,Some(Ok(21)),true),Update::Repair(r) if r==setup.request)
        );
        assert!(matches!(
            setup.advance(now, Some(Err(CANCELLED)), true),
            Update::Failed(CANCELLED)
        ));
        assert!(matches!(
            setup.advance(now + DEADLINE, None, true),
            Update::Failed(_)
        ));
        setup.cancel(now);
        assert!(matches!(setup.advance(now, None, true), Update::Wait));
        assert!(matches!(
            setup.advance(now, Some(Ok(24)), true),
            Update::Failed(CLEANUP)
        ));
    }

    #[test]
    fn temporary_access_requires_a_live_helper_until_stop() {
        let now = Instant::now();
        for mode in [StartMode::TrustForSession, StartMode::Manual] {
            let mut setup = fixture(mode, now);
            assert!(matches!(setup.advance(now,None,true),Update::Start(r) if r==setup.request));
            assert!(matches!(setup.advance(now, None, true), Update::Wait));
            setup.bound().unwrap();
            let result = setup.advance(now, Some(Ok(0)), true);
            if mode == StartMode::TrustForSession {
                assert!(matches!(result, Update::Failed(_)));
            } else {
                assert!(matches!(result, Update::Done));
            }
            setup.cancel(now);
            assert!(matches!(
                setup.advance(now, Some(Ok(0)), false),
                Update::Done
            ));
        }
    }

    #[test]
    fn firewall_arguments_are_typed_and_never_include_the_adapter_label() {
        for (addr, subnet) in [
            ("192.168.50.7", "192.168.50.0"),
            ("fd12:3456::1", "fd12:3400::"),
        ] {
            let record = adapter(
                "untrusted-label",
                InterfaceKind::WiFi,
                NetworkProfile::Private,
                addr,
            );
            let scope = Scope::new(&record, addr.parse().unwrap()).unwrap();
            assert_eq!(scope.subnet.to_string(), subnet);
            assert!(Scope::new(&record, "192.0.2.7".parse().unwrap()).is_none());
            let request = StartRequest {
                revision: 7,
                index: 0,
                port: 54321,
                mode: StartMode::TrustForSession,
            };
            let args = scope.parameters(request, false, 1);
            assert!(!args.contains("untrusted-label"));
            assert!(args.contains("54321 'Public' 0 '00000000000000000000000000000001'"));
            assert_eq!(args.matches('"').count(), 2);
            assert!(args.len() < 30000);
        }
    }
}
