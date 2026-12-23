//! Windows personal test composition. The local UI only exchanges snapshots
//! and bounded semantic commands with this reactor.

use crate::control::ControlInbox;
use crate::listener_safety::ListenerSessionSafety;
use crate::pairing::{PairingCoordinator, PairingInbox, pairing_channel_with_control};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr};
use std::num::{NonZeroU16, NonZeroU64};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use tether_config::{DesktopSettings, DeviceId, DeviceRevocation, SettingsStore, StorageError};
use tether_input_core::{DispatcherConfig, InputBackend, InputDispatcher};
use tether_input_windows::WindowsBackend;
use tether_network::assets::EmbeddedAssets;
use tether_network::http1::StaticHttpServer;
use tether_network::interfaces::{
    ApprovedSelection, DefaultExclusion, Interface, InterfaceError, InterfaceInventory,
};
use tether_network::supervisor::{ListenerStatus, ListenerSupervisor, SupervisorError};
use tether_network::windows_tcp::{TcpError, TcpOperation, WindowsListenerDriver};
use tether_pairing::{ApprovalDecision, HostScope};
use tether_protocol::validation::Limits;
use tether_session::actor::{
    Availability, GlobalStop, SafetySignal, SessionActor, TransportGeneration,
};
use tokio::task::JoinSet;

mod firewall;

const DEFAULT_PORT: u16 = 54321;
pub const PORT_OPTIONS: [u16; 4] = [DEFAULT_PORT, 55001, 57181, 59631];
const TICK: Duration = Duration::from_millis(16);
const INVENTORY_POLL: Duration = Duration::from_secs(2);
const AUTOMATIC_LISTEN_WINDOW: Duration = Duration::from_secs(30);
const DESKTOP_POLL: Duration = Duration::from_millis(200);
const QR_LIFETIME: Duration = Duration::from_secs(120);
const WINDOWS_STOP: u8 = 1;
const STOP: u8 = 2;
const QUIT: u8 = 3;
const MAX_TASKS: usize = 64;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum StartMode {
    Manual,
    Automatic,
    TrustForSession,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct StartRequest {
    pub revision: u64,
    pub index: usize,
    pub port: u16,
    pub mode: StartMode,
}

#[derive(Clone, Copy)]
pub enum Command {
    Refresh,
    Start(StartRequest),
    AllowNetwork {
        request: StartRequest,
        repair: bool,
    },
    NewCode,
    Decide {
        generation: u64,
        request: u64,
        approve: bool,
    },
    RevokePhones,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Phase {
    Startup,
    ChooseNetwork,
    Starting,
    Listening,
    Stopping,
    Unavailable,
}

#[derive(Clone)]
pub struct NetworkChoice {
    pub session_only: bool,
    pub index: usize,
    pub label: String,
    pub address: IpAddr,
    pub auto_listen_available: bool,
    pub auto_listen_saved: bool,
}

// Display only. A blocked adapter has no selection index or listener address.
#[derive(Clone)]
pub struct BlockedNetwork {
    pub label: String,
    pub reason: NetworkBlock,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum NetworkBlock {
    Public,
    Unverified,
    NoAddress,
}

#[derive(Clone)]
pub struct PendingPhone {
    pub id: u64,
    pub label: String,
}

// Deliberately has no Debug: its pairing fragment is secret until consumed.
#[derive(Clone)]
pub struct Snapshot {
    pub phase: Phase,
    pub configuring: bool,
    pub repair: Option<StartRequest>,
    pub session_only: bool,
    pub networks: Vec<NetworkChoice>,
    pub blocked_networks: Vec<BlockedNetwork>,
    pub inventory_revision: u64,
    pub port: u16,
    pub generation: u64,
    pub phones: Vec<PendingPhone>,
    pub offer: Option<String>,
    pub listening_address: Option<SocketAddr>,
    pub paired: usize,
    pub connected: usize,
    pub controlling: bool,
    pub notice: Option<&'static str>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            phase: Phase::Startup,
            configuring: false,
            repair: None,
            session_only: false,
            networks: Vec::new(),
            blocked_networks: Vec::new(),
            inventory_revision: 0,
            port: DEFAULT_PORT,
            generation: 0,
            phones: Vec::new(),
            offer: None,
            listening_address: None,
            paired: 0,
            connected: 0,
            controlling: false,
            notice: None,
        }
    }
}

struct Shared {
    view: Mutex<Snapshot>,
    stop: AtomicU8,
    safety: Mutex<Option<SafetySignal>>,
}

pub struct Pilot {
    shared: Arc<Shared>,
    commands: SyncSender<Command>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Clone)]
pub struct StopHandle(Arc<Shared>);

impl StopHandle {
    pub fn stop(&self) {
        request_stop(&self.0, WINDOWS_STOP);
    }
}

impl Pilot {
    /// Starts the local reactor. Non-loopback binding requires a later command
    /// matching a freshly published inventory revision or a saved opt-in.
    ///
    /// # Errors
    /// Returns a closed message if the reactor could not be started.
    pub fn spawn(app_data: PathBuf, assets: EmbeddedAssets) -> Result<Self, &'static str> {
        let shared = Arc::new(Shared {
            view: Mutex::new(Snapshot::default()),
            stop: AtomicU8::new(0),
            safety: Mutex::new(None),
        });
        let (commands, inbox) = sync_channel(8);
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("tether-control".into())
                .spawn(move || {
                    let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(&app_data, assets, &shared, inbox)
                    }));
                    let message = match guarded {
                        Ok(Ok(())) => return,
                        Ok(Err(message)) => message,
                        Err(_) => "Control stopped after an internal error.",
                    };
                    if let Ok(mut old) = shared.view.lock() {
                        *old = Snapshot {
                            phase: Phase::Unavailable,
                            notice: Some(message),
                            ..Snapshot::default()
                        };
                    }
                })
                .map_err(|_| "Could not start the control service.")?
        };
        Ok(Self {
            shared,
            commands,
            worker: Mutex::new(Some(worker)),
        })
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        self.shared.view.lock().map_or_else(
            |_| Snapshot {
                phase: Phase::Unavailable,
                ..Snapshot::default()
            },
            |view| view.clone(),
        )
    }

    /// Enqueues one foreground request without blocking the local UI.
    ///
    /// # Errors
    /// Returns a closed message when the service is busy or unavailable.
    pub fn send(&self, command: Command) -> Result<(), &'static str> {
        self.commands
            .try_send(command)
            .map_err(|_| "Tether is busy or unavailable. Try again.")
    }

    pub fn stop(&self) {
        request_stop(&self.shared, STOP);
    }

    #[must_use]
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle(Arc::clone(&self.shared))
    }

    pub fn shutdown(&self) {
        request_stop(&self.shared, QUIT);
        if let Ok(mut worker) = self.worker.lock()
            && let Some(worker) = worker.take()
        {
            let _ = worker.join();
        }
    }
}

impl Drop for Pilot {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn request_stop(shared: &Shared, level: u8) {
    shared.stop.fetch_max(level, Ordering::AcqRel);
    if let Ok(signal) = shared.safety.lock()
        && let Some(signal) = &*signal
    {
        signal.request(GlobalStop::RetireTransport);
    }
}

type Listener = ListenerSupervisor<WindowsListenerDriver, ListenerSessionSafety>;
type Actor<'a> = SessionActor<'a, WindowsBackend, DeviceId>;

#[derive(Clone, Copy)]
struct AutomaticListen {
    deadline: Instant,
    next_attempt: Instant,
}

impl AutomaticListen {
    fn new(now: Instant) -> Self {
        Self {
            deadline: now + AUTOMATIC_LISTEN_WINDOW,
            next_attempt: now,
        }
    }

    fn retry(self, error: SupervisorError<TcpError>, now: Instant) -> Option<Self> {
        let retryable = is_network_interruption(error)
            || matches!(
                error,
                SupervisorError::Socket(TcpError::Io {
                    operation: TcpOperation::Bind,
                    kind: ErrorKind::AddrInUse,
                })
            );
        (retryable && now < self.deadline).then_some(Self {
            next_attempt: now + INVENTORY_POLL,
            ..self
        })
    }
}

struct Reactor {
    listener: Listener,
    firewall: Option<firewall::Setup>,
    repair: Option<StartRequest>,
    pairing: PairingCoordinator,
    pairing_inbox: PairingInbox,
    control: ControlInbox,
    store: SettingsStore,
    origin: Instant,
    requested: Option<SocketAddr>,
    session_only: bool,
    active: Option<NonZeroU64>,
    offer: Option<(String, Instant)>,
    notice: Option<&'static str>,
    inventory_error: Option<&'static str>,
    automatic_listen: Option<AutomaticListen>,
    next_network_recovery: Option<Instant>,
}

fn run(
    app_data: &Path,
    assets: EmbeddedAssets,
    shared: &Shared,
    commands: Receiver<Command>,
) -> Result<(), &'static str> {
    let (store, _) = SettingsStore::open(app_data).map_err(|error| match error {
        StorageError::LockHeld => "Another Tether process is using the private settings.",
        StorageError::PlatformPermissionEnforcementUnavailable => {
            "Windows could not verify owner-only access to Tether’s settings."
        }
        _ => "Could not open Tether’s private settings.",
    })?;
    if store.snapshot().is_none() || store.identity_snapshot().is_none() {
        return Err("Private settings or device identity needs recovery.");
    }
    let backend = WindowsBackend::new();
    let status = backend.status();
    if !status.available {
        return Err("Open Tether from your unlocked Windows desktop.");
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Could not start Windows networking.")?;
    let mut dispatcher = InputDispatcher::start(backend, DispatcherConfig::default())
        .map_err(|_| "Could not start Windows input.")?;
    let mut actor =
        SessionActor::without_transport(&mut dispatcher, status, Limits::HARD, Duration::ZERO);
    let signal = actor.safety_signal();
    if let Ok(mut destination) = shared.safety.lock() {
        *destination = Some(signal.clone());
    }
    let origin = Instant::now();
    let (bridge, pairing_inbox, control) = pairing_channel_with_control(origin);
    let server = Arc::new(StaticHttpServer::with_pairing(assets, bridge));
    let automatic_listen = store
        .snapshot()
        .filter(|snapshot| snapshot.settings().startup_network().is_some())
        .filter(|_| has_paired_phone(&store, None, SystemTime::now()))
        .map(|_| AutomaticListen::new(origin));
    let mut reactor = Reactor {
        firewall: None,
        repair: None,
        listener: ListenerSupervisor::new(
            WindowsListenerDriver::default(),
            ListenerSessionSafety::new(signal),
        ),
        pairing: PairingCoordinator::new(actor.safety_signal()),
        pairing_inbox,
        control,
        store,
        origin,
        requested: None,
        session_only: false,
        active: None,
        offer: None,
        notice: None,
        inventory_error: None,
        automatic_listen,
        next_network_recovery: None,
    };
    runtime.block_on(reactor.run(&mut actor, shared, commands, server));
    drop(actor);
    let _result = dispatcher.shutdown();
    Ok(())
}

impl Reactor {
    async fn run(
        &mut self,
        actor: &mut Actor<'_>,
        shared: &Shared,
        commands: Receiver<Command>,
        server: Arc<StaticHttpServer<crate::pairing::PairingHttpBridge>>,
    ) {
        let mut tasks = JoinSet::new();
        let mut next_inventory = self.origin;
        let mut next_desktop = self.origin;
        let mut quitting = None;
        loop {
            let now = Instant::now();
            let request = shared.stop.swap(0, Ordering::AcqRel);
            if request != 0 {
                if request == WINDOWS_STOP
                    && (self.requested.is_some()
                        || self.automatic_listen.is_some()
                        || self.firewall.is_some())
                {
                    self.notice =
                        Some("Windows paused control. After unlocking, select your network again.");
                } else if request == STOP {
                    self.notice = None;
                }
                self.stop(now);
                // Discard any earlier start/approve clicks when control stops.
                for _ in 0..8 {
                    let _ = commands.try_recv();
                }
                if request == QUIT {
                    quitting.get_or_insert(now + Duration::from_secs(3));
                }
            }
            if now >= next_desktop {
                next_desktop = now + DESKTOP_POLL;
                if self.requested.is_some() && !WindowsBackend::desktop_available() {
                    self.stop(now);
                    self.notice = Some("Windows desktop changed. Start again after unlocking.");
                }
            }
            self.control.drive(actor);
            if quitting.is_none()
                && self.requested.is_some()
                && actor.snapshot().availability == Availability::Faulted
            {
                self.stop(now);
                self.notice = Some("Windows input became unavailable. Quit and reopen Tether.");
            }
            if let Err(error) = self.listener.poll_transition(now)
                && (error != SupervisorError::Faulted || self.notice.is_none())
            {
                self.handle_listener_error(error, now);
            }
            self.synchronize(actor, now);
            self.poll_firewall(now);
            if let Some(deadline) = quitting {
                if matches!(
                    self.listener.status(),
                    ListenerStatus::Stopped | ListenerStatus::Faulted
                ) || now >= deadline
                {
                    break;
                }
            } else {
                if self.listener.status() == ListenerStatus::Stopped && now >= next_inventory {
                    self.refresh(now);
                    next_inventory = now + INVENTORY_POLL;
                }
                if let Ok(command) = commands.try_recv() {
                    self.command(command, now);
                }
                self.try_automatic_listen(now);
                self.pairing_inbox
                    .process_one(&mut self.pairing, &mut self.store);
                self.pairing_inbox
                    .process_control_one(&mut self.pairing, &mut self.store);
                while tasks.try_join_next().is_some() {}
                for _ in 0..8 {
                    if self.active.is_none() || tasks.len() >= MAX_TASKS {
                        break;
                    }
                    match self.listener.poll_accept(Instant::now()) {
                        Ok(Some((transport, admission))) => {
                            let server = Arc::clone(&server);
                            tasks.spawn(async move {
                                let _ = server.serve_windows(transport, admission, None).await;
                            });
                        }
                        Ok(None) => break,
                        Err(error) => {
                            self.handle_listener_error(error, Instant::now());
                            break;
                        }
                    }
                }
            }
            self.publish(shared, actor, Instant::now());
            self.control.wait_for_activity(TICK).await;
        }
        tasks.shutdown().await;
        self.control.drive(actor);
    }

    fn refresh(&mut self, now: Instant) {
        if self.listener.status() == ListenerStatus::Stopped
            && self.listener.request_inventory(now).is_err()
        {
            self.inventory_error = Some("Could not read Windows network interfaces.");
        }
    }

    fn stop(&mut self, now: Instant) {
        self.repair = None;
        if let Some(setup) = &mut self.firewall {
            setup.cancel(now);
        }
        self.automatic_listen = None;
        self.requested = None;
        self.session_only = false;
        self.offer = None;
        if let Some(generation) = self.active.take() {
            self.pairing.retire_transport(generation);
        }
        let _ = self.listener.stop(now);
    }

    fn handle_listener_error(&mut self, error: SupervisorError<TcpError>, now: Instant) {
        if self.requested.is_none()
            && self.listener.status() == ListenerStatus::Stopped
            && matches!(error, SupervisorError::Interface(_))
        {
            if let Some(setup) = &mut self.firewall {
                setup.cancel(now);
            }
            // The failed refresh already retired the cached inventory.
            // A later refresh can still verify the network within this window.
            self.inventory_error = Some(transition_notice(error, false));
            return;
        }
        let recovering_live = !self.session_only
            && self.active.is_some()
            && is_network_interruption(error)
            && self
                .next_network_recovery
                .is_none_or(|earliest| now >= earliest)
            && self
                .store
                .snapshot()
                .is_some_and(|snapshot| snapshot.settings().startup_network().is_some())
            && self.requested.is_some_and(|endpoint| {
                has_paired_phone(
                    &self.store,
                    Some(&HostScope::ip(endpoint.ip())),
                    SystemTime::now(),
                )
            });
        let retry = self
            .automatic_listen
            .and_then(|attempt| attempt.retry(error, now));
        self.notice = Some(transition_notice(error, self.requested.is_some()));
        self.stop(now);
        if recovering_live {
            let recovery = AutomaticListen::new(now);
            self.automatic_listen = Some(recovery);
            self.next_network_recovery = Some(recovery.deadline);
            self.notice = Some("Connection interrupted. Checking the saved private network.");
        } else if let Some(retry) = retry {
            self.automatic_listen = Some(retry);
            self.notice = Some("Waiting to reopen the saved private network.");
        }
    }

    fn try_automatic_listen(&mut self, now: Instant) {
        let Some(attempt) = self.automatic_listen else {
            return;
        };
        if now >= attempt.deadline {
            self.automatic_listen = None;
            if self.requested.is_some() {
                return;
            }
            self.notice = Some(
                "Automatic listening did not resume. Click Start on this network to try again.",
            );
            return;
        }
        if self.firewall.is_some()
            || now < attempt.next_attempt
            || self.listener.status() != ListenerStatus::Stopped
        {
            return;
        }
        let Some((selection, endpoint)) = self.startup_selection() else {
            return;
        };
        if !WindowsBackend::desktop_available() {
            return;
        }
        match self.listener.start(selection, now) {
            Ok(()) => {
                self.requested = Some(endpoint);
                self.notice = None;
            }
            Err(error) => self.handle_listener_error(error, now),
        }
    }

    fn startup_selection(&self) -> Option<(ApprovedSelection, SocketAddr)> {
        let settings = self.store.snapshot()?;
        let settings = settings.settings();
        let inventory = self.listener.inventory().current()?;
        let [id] = settings.approved_interfaces() else {
            return None;
        };
        let record = inventory
            .records()
            .iter()
            .find(|record| record.id() == id)?;
        if record.default_exclusion().is_some() {
            return None;
        }
        let address = eligible(record).ok()?;
        let host = HostScope::ip(address);
        if !has_paired_phone(&self.store, Some(&host), SystemTime::now()) {
            return None;
        }
        Some((
            inventory.restore_startup(settings).ok()?,
            SocketAddr::new(address, settings.server_port()?),
        ))
    }

    fn synchronize(&mut self, actor: &mut Actor<'_>, now: Instant) {
        let ListenerStatus::Listening { generation } = self.listener.status() else {
            if let Some(previous) = self.active.take() {
                self.pairing.retire_transport(previous);
                if let Some(setup) = &mut self.firewall {
                    setup.cancel(now);
                }
                self.offer = None;
                self.requested = None;
                self.session_only = false;
                self.notice = Some("Network changed. Select your network again to continue.");
            }
            return;
        };
        if self.active == Some(generation) {
            return;
        }
        if self.requested.is_none()
            || self
                .control
                .recover_transport(actor, TransportGeneration(generation))
                .is_err()
            || self.pairing.activate_transport(generation).is_err()
        {
            self.stop(now);
            self.notice = Some("Could not safely enable control. Quit and reopen Tether.");
            return;
        }
        self.active = Some(generation);
        if let Some(setup) = &mut self.firewall
            && let Err(message) = setup.bound()
        {
            self.stop(now);
            self.notice = Some(message);
            return;
        }
        self.automatic_listen = None;
        self.issue_offer(now);
    }

    fn command(&mut self, command: Command, now: Instant) {
        match command {
            Command::Refresh => self.refresh(now),
            Command::Start(request) => {
                if self.firewall.is_some() {
                    return;
                }
                self.automatic_listen = None;
                self.next_network_recovery = None;
                self.repair = None;
                self.notice = self.start(request, now).err();
            }
            Command::AllowNetwork { request, repair } => {
                if self.firewall.is_some() {
                    return;
                }
                self.automatic_listen = None;
                self.next_network_recovery = None;
                self.notice = self.allow_network(request, repair, now).err();
            }
            Command::NewCode => self.issue_offer(now),
            Command::Decide {
                generation,
                request,
                approve,
            } => {
                self.notice = self.decide(generation, request, approve, now).err();
            }
            Command::RevokePhones => {
                let revision = self
                    .store
                    .devices_snapshot()
                    .map(tether_config::DevicesSnapshot::revision);
                self.notice =
                    match self
                        .pairing
                        .revoke(&mut self.store, revision, DeviceRevocation::All)
                    {
                        Ok(_) => Some("Paired phones were removed."),
                        Err(_) => Some("Could not safely update paired phones."),
                    };
                self.stop(now);
            }
        }
    }

    fn allow_network(
        &mut self,
        request: StartRequest,
        repair: bool,
        now: Instant,
    ) -> Result<(), &'static str> {
        if repair && self.repair != Some(request) {
            return Err("Review the current network and check firewall access again.");
        }
        self.repair = None;
        let (record, address, _) = self.validate_start(request)?;
        self.firewall = Some(firewall::Setup::begin(
            request, record, address, repair, now,
        )?);
        Ok(())
    }

    fn poll_firewall(&mut self, now: Instant) {
        let Some(setup) = &mut self.firewall else {
            return;
        };
        if setup.waiting()
            && self
                .listener
                .inventory()
                .current()
                .is_none_or(|inventory| inventory.revision() != setup.request.revision)
        {
            setup.cancel(now);
            self.notice = Some("Network changed. Check the selection and try again.");
        }
        match setup.poll(now) {
            firewall::Update::Wait => {}
            firewall::Update::Start(request) => {
                if let Err(message) = self.start(request, now) {
                    self.stop(now);
                    self.notice = Some(message);
                }
            }
            firewall::Update::Repair(request) => {
                self.firewall = None;
                self.repair = Some(request);
                self.notice = Some(
                    "Windows previously blocked Tether. Repair allows the selected TCP port through that block.",
                );
            }
            firewall::Update::Done => self.firewall = None,
            firewall::Update::Failed(message) => {
                self.firewall = None;
                self.stop(now);
                self.notice = Some(message);
            }
        }
    }

    fn validate_start(
        &self,
        request: StartRequest,
    ) -> Result<(&Interface, IpAddr, NonZeroU16), &'static str> {
        let StartRequest {
            revision,
            index,
            port,
            mode,
        } = request;
        if self.listener.status() != ListenerStatus::Stopped || !WindowsBackend::desktop_available()
        {
            return Err("Unlock Windows and wait for control to stop before starting again.");
        }
        let inventory = self
            .listener
            .inventory()
            .current()
            .ok_or("Refresh the network list before starting.")?;
        if inventory.revision() != revision {
            return Err("The network changed. Select it again.");
        }
        let record = inventory
            .records()
            .get(index)
            .ok_or("Select a current network.")?;
        let session_only = mode == StartMode::TrustForSession;
        if session_only != record.can_trust_for_session() {
            return Err("Select a current network and confirm its profile.");
        }
        let address = eligible(record).map_err(|_| "This network is unavailable.")?;
        let current = self
            .store
            .snapshot()
            .ok_or("Private settings are unavailable.")?;
        let port = approved_port(port, current.settings().server_port())?;
        Ok((record, address, port))
    }

    fn start(&mut self, request: StartRequest, now: Instant) -> Result<(), &'static str> {
        let (record, address, port) = self.validate_start(request)?;
        let StartRequest {
            revision,
            index,
            mode,
            ..
        } = request;
        let session_only = mode == StartMode::TrustForSession;
        let inventory = self
            .listener
            .inventory()
            .current()
            .ok_or("Refresh the network list before starting.")?;
        let current = self
            .store
            .snapshot()
            .ok_or("Private settings are unavailable.")?;
        let selection = if session_only {
            inventory
                .approve_for_session(revision, index, port)
                .map_err(|_| "Refresh the network list and confirm trust again.")?
        } else {
            let selection = inventory
                .approve(revision, std::slice::from_ref(record.id()), port)
                .map_err(|_| "This network cannot be used for control.")?;
            let (mut settings, _) = selection
                .project_settings(current.settings(), false)
                .map_err(|_| "Could not save network approval.")?;
            let selection = if mode == StartMode::Automatic {
                let network = inventory.startup_network(record.id()).ok_or(
                    "Could not verify this network for automatic listening. Clear the checkbox to start manually.",
                )?;
                settings = settings
                    .with_startup_network(Some(network))
                    .map_err(|_| "Could not save automatic listening.")?;
                inventory
                    .restore_startup(&settings)
                    .map_err(|_| "Could not verify automatic listening on this network.")?
            } else {
                selection
            };
            self.store
                .commit(current.revision(), settings)
                .map_err(|_| "Could not save network approval.")?;
            selection
        };
        self.listener
            .start(selection, now)
            .map_err(|_| "Could not start listening on the selected network.")?;
        self.requested = Some(SocketAddr::new(address, port.get()));
        self.session_only = session_only;
        Ok(())
    }

    fn issue_offer(&mut self, now: Instant) {
        let (Some(generation), Some(endpoint)) = (self.active, self.requested) else {
            return;
        };
        if let Ok(token) =
            self.pairing
                .issue_qr(&self.store, generation, now, HostScope::ip(endpoint.ip()))
        {
            self.offer = Some((
                format!("http://{endpoint}/#pair={}", token.encode_for_fragment()),
                now + QR_LIFETIME,
            ));
            self.notice = None;
        } else {
            self.offer = None;
            self.notice = Some("Could not create a pairing code.");
        }
    }

    fn decide(
        &mut self,
        generation: u64,
        request: u64,
        approve: bool,
        now: Instant,
    ) -> Result<(), &'static str> {
        let generation = self
            .active
            .filter(|current| current.get() == generation)
            .ok_or("That pairing request is no longer current.")?;
        let id = self
            .pairing
            .approvals(generation, now)
            .map_err(|_| "That pairing request expired.")?
            .find(|approval| approval.id().get() == request && !approval.is_approved())
            .map(tether_pairing::Approval::id)
            .ok_or("That pairing request expired.")?;
        let decision = if approve {
            ApprovalDecision::Approve
        } else {
            ApprovalDecision::Deny
        };
        self.pairing
            .decide(generation, now, id, decision)
            .map_err(|_| "That pairing request expired.")?;
        self.offer = None;
        Ok(())
    }

    fn publish(&mut self, shared: &Shared, actor: &Actor<'_>, now: Instant) {
        let phase = match self.listener.status() {
            ListenerStatus::Listening { .. } if self.active.is_some() => Phase::Listening,
            ListenerStatus::Draining if self.requested.is_none() => Phase::Stopping,
            ListenerStatus::Stopped => Phase::ChooseNetwork,
            ListenerStatus::Faulted => Phase::Unavailable,
            _ => Phase::Starting,
        };
        let phase = if actor.snapshot().availability == Availability::Faulted {
            Phase::Unavailable
        } else {
            phase
        };
        let settings = self
            .store
            .snapshot()
            .map(tether_config::SettingsSnapshot::settings);
        let (inventory_revision, networks, blocked_networks) = if phase == Phase::ChooseNetwork {
            network_choices(self.listener.inventory(), settings)
        } else {
            (0, Vec::new(), Vec::new())
        };
        if inventory_revision != 0 || phase != Phase::ChooseNetwork {
            self.inventory_error = None;
        }
        let phones = self
            .active
            .and_then(|generation| self.pairing.approvals(generation, now).ok())
            .map_or_else(Vec::new, |approvals| {
                approvals
                    .filter(|a| !a.is_approved())
                    .map(|a| PendingPhone {
                        id: a.id().get(),
                        label: a.label().for_display().to_owned(),
                    })
                    .collect()
            });
        if self
            .offer
            .as_ref()
            .is_some_and(|(_, deadline)| now >= *deadline)
        {
            self.offer = None;
        }
        let session = actor.snapshot();
        let port = settings
            .and_then(DesktopSettings::server_port)
            .filter(|&port| port >= 1024)
            .unwrap_or(DEFAULT_PORT);
        if let Ok(mut view) = shared.view.lock() {
            *view = Snapshot {
                phase,
                configuring: self.firewall.is_some() && phase == Phase::ChooseNetwork,
                repair: self
                    .repair
                    .filter(|request| request.revision == inventory_revision),
                session_only: self.session_only,
                networks,
                blocked_networks,
                inventory_revision,
                port,
                generation: self.active.map_or(0, NonZeroU64::get),
                phones,
                offer: self.offer.as_ref().map(|(offer, _)| offer.clone()),
                listening_address: self.active.and(self.requested),
                paired: self
                    .store
                    .devices_snapshot()
                    .map_or(0, |value| value.devices().len()),
                connected: session.connections,
                controlling: session.has_owner,
                notice: self.notice.or(self.inventory_error).or(self
                    .automatic_listen
                    .map(|_| "Checking the saved private network.")),
            };
        }
    }
}

fn approved_port(port: u16, saved: Option<u16>) -> Result<NonZeroU16, &'static str> {
    if PORT_OPTIONS.contains(&port) || (port >= 1024 && saved == Some(port)) {
        return NonZeroU16::new(port).ok_or("Select a connection port from the list.");
    }
    Err("Select a connection port from the list.")
}

fn is_network_interruption(error: SupervisorError<TcpError>) -> bool {
    matches!(
        error,
        SupervisorError::Interface(_) | SupervisorError::Socket(TcpError::StaleAuthority)
    )
}

fn transition_notice(error: SupervisorError<TcpError>, starting_or_active: bool) -> &'static str {
    match error {
        SupervisorError::Socket(TcpError::Io {
            operation: TcpOperation::Bind,
            kind: ErrorKind::AddrInUse | ErrorKind::PermissionDenied,
        }) => {
            "Windows blocked this port or another app is using it. Choose a different connection port and click Start again."
        }
        SupervisorError::Interface(InterfaceError::InventoryLimit) if !starting_or_active => {
            "Windows reported too many network entries. Disconnect unused adapters and click Refresh."
        }
        SupervisorError::Interface(_) if !starting_or_active => {
            "Could not read Windows network interfaces. Click Refresh and try again."
        }
        SupervisorError::Interface(_) => {
            "The selected network changed or became unavailable. Select it again."
        }
        SupervisorError::Faulted
        | SupervisorError::Safety(_)
        | SupervisorError::ReleaseTimedOut
        | SupervisorError::CleanupFailed => {
            "Tether could not confirm a safe input state. Close and reopen Tether."
        }
        _ => "Could not listen on the selected network.",
    }
}

fn eligible(interface: &Interface) -> Result<IpAddr, DefaultExclusion> {
    if let Some(reason) = interface.default_exclusion()
        && !interface.can_trust_for_session()
    {
        return Err(reason);
    }
    interface
        .addresses()
        .iter()
        .filter(|address| address.is_usable())
        .min_by_key(|address| address.address().is_ipv6())
        .map(tether_network::interfaces::AssignedAddress::address)
        .ok_or(DefaultExclusion::NoUsableAddress)
}

fn has_paired_phone(store: &SettingsStore, host: Option<&HostScope>, now: SystemTime) -> bool {
    store.devices_snapshot().is_some_and(|snapshot| {
        snapshot
            .devices()
            .iter()
            .any(|device| device.is_valid_at(now) && host.is_none_or(|host| device.host() == host))
    })
}

fn network_choices(
    inventory: &InterfaceInventory,
    settings: Option<&DesktopSettings>,
) -> (u64, Vec<NetworkChoice>, Vec<BlockedNetwork>) {
    let Some(snapshot) = inventory.current() else {
        return (0, Vec::new(), Vec::new());
    };
    let mut choices = Vec::new();
    let mut blocked = Vec::new();
    for (index, record) in snapshot.records().iter().enumerate() {
        let session_only = record.can_trust_for_session();
        match eligible(record) {
            Ok(address) => {
                let network = snapshot.startup_network(record.id());
                choices.push(NetworkChoice {
                    session_only,
                    index,
                    label: record.name().to_owned(),
                    address,
                    auto_listen_available: network.is_some(),
                    auto_listen_saved: network.is_some()
                        && settings.is_some_and(|settings| {
                            settings.approved_interfaces() == std::slice::from_ref(record.id())
                                && settings.startup_network() == network
                        }),
                });
            }
            Err(exclusion) => {
                let reason = match exclusion {
                    DefaultExclusion::PublicProfile => NetworkBlock::Public,
                    DefaultExclusion::UnknownProfile => NetworkBlock::Unverified,
                    DefaultExclusion::NoUsableAddress => NetworkBlock::NoAddress,
                    DefaultExclusion::LinkUnavailable
                    | DefaultExclusion::PointToPoint
                    | DefaultExclusion::NonDefaultKind => continue,
                };
                blocked.push(BlockedNetwork {
                    label: record.name().to_owned(),
                    reason,
                });
            }
        }
    }
    choices.sort_by_key(|choice| choice.session_only);
    (snapshot.revision(), choices, blocked)
}

#[cfg(test)]
mod tests {
    use super::{AUTOMATIC_LISTEN_WINDOW, AutomaticListen, INVENTORY_POLL, Instant};
    use super::{DEFAULT_PORT, ErrorKind, PORT_OPTIONS, SupervisorError, TcpError, TcpOperation};
    use super::{
        NetworkBlock, approved_port, eligible, is_network_interruption, network_choices,
        transition_notice,
    };
    use tether_config::ApprovedInterfaceId;
    use tether_network::interfaces::{
        AddressState, AssignedAddress, IdentityPersistence, Interface, InterfaceError,
        InterfaceIndexes, InterfaceInventory, InterfaceKind, InterfaceStatus, LinkState,
        NetworkProfile,
    };

    pub(super) fn adapter(
        name: &str,
        kind: InterfaceKind,
        profile: NetworkProfile,
        ip: &str,
    ) -> Interface {
        Interface::new(
            ApprovedInterfaceId::new(name.to_owned()).unwrap(),
            name,
            IdentityPersistence::Stable,
            InterfaceIndexes {
                ipv4: std::num::NonZeroU32::new(4),
                ipv6: std::num::NonZeroU32::new(4),
            },
            InterfaceStatus {
                kind,
                link: LinkState::Up,
                profile,
            },
            vec![AssignedAddress::new(ip.parse().unwrap(), 24, AddressState::Preferred).unwrap()],
        )
        .unwrap()
    }

    #[test]
    fn wifi_without_session_evidence_requires_a_private_profile_and_usable_address() {
        let mut inventory = InterfaceInventory::default();
        let wifi = |profile, ip| adapter("Wi-Fi", InterfaceKind::WiFi, profile, ip);
        for (profile, ip, reason) in [
            (NetworkProfile::Public, "192.168.1.8", NetworkBlock::Public),
            (
                NetworkProfile::Unknown,
                "192.168.1.8",
                NetworkBlock::Unverified,
            ),
            (
                NetworkProfile::Private,
                "169.254.1.8",
                NetworkBlock::NoAddress,
            ),
        ] {
            let record = wifi(profile, ip);
            assert!(eligible(&record).is_err());
            inventory.refresh(Ok(vec![record])).unwrap();
            let (_, choices, blocked) = network_choices(&inventory, None);
            assert!(choices.is_empty());
            assert_eq!(blocked.len(), 1);
            assert_eq!(blocked[0].label, "Wi-Fi");
            assert!(blocked[0].reason == reason);
        }
        inventory
            .refresh(Ok(vec![wifi(NetworkProfile::Private, "192.168.1.8")]))
            .unwrap();
        let (revision, choices, blocked) = network_choices(&inventory, None);
        assert!(blocked.is_empty());
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].label, "Wi-Fi");
        assert!(!choices[0].auto_listen_available && !choices[0].auto_listen_saved);
        inventory
            .refresh(Ok(vec![wifi(NetworkProfile::Public, "192.168.1.8")]))
            .unwrap();
        let (changed, choices, _) = network_choices(&inventory, None);
        assert_ne!(changed, revision);
        assert!(choices.is_empty());
    }

    #[test]
    fn blocked_wifi_does_not_renumber_other_choices_or_expose_virtual_adapters() {
        let mut inventory = InterfaceInventory::default();
        inventory
            .refresh(Ok(vec![
                adapter(
                    "a",
                    InterfaceKind::WiFi,
                    NetworkProfile::Public,
                    "192.168.1.8",
                ),
                adapter(
                    "b",
                    InterfaceKind::Virtual,
                    NetworkProfile::Private,
                    "192.168.2.8",
                ),
                adapter(
                    "c",
                    InterfaceKind::Ethernet,
                    NetworkProfile::Private,
                    "192.168.3.8",
                ),
            ]))
            .unwrap();
        let (_, choices, blocked) = network_choices(&inventory, None);
        assert_eq!(blocked.len(), 1);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].index, 2);
        assert_eq!(choices[0].label, "c");
        inventory.retire();
        let (revision, choices, blocked) = network_choices(&inventory, None);
        assert_eq!(revision, 0);
        assert!(choices.is_empty() && blocked.is_empty());
    }

    #[test]
    fn a_port_change_requires_an_explicit_valid_selection() {
        for port in PORT_OPTIONS {
            assert_eq!(approved_port(port, Some(DEFAULT_PORT)).unwrap().get(), port);
        }
        assert_eq!(approved_port(55002, Some(55002)).unwrap().get(), 55002);
        for port in [0, 80, 55002] {
            assert!(approved_port(port, Some(DEFAULT_PORT)).is_err());
        }
        assert!(approved_port(80, Some(80)).is_err());
    }

    #[test]
    fn a_blocked_or_occupied_port_has_actionable_guidance() {
        for kind in [ErrorKind::PermissionDenied, ErrorKind::AddrInUse] {
            let error = SupervisorError::Socket(TcpError::Io {
                operation: TcpOperation::Bind,
                kind,
            });
            assert!(transition_notice(error, true).contains("Choose a different connection port"));
        }
    }

    #[test]
    fn automatic_listen_retries_transient_failures_without_extending_its_deadline() {
        let now = Instant::now();
        let attempt = AutomaticListen::new(now);
        let lost_inventory = SupervisorError::Interface(InterfaceError::StaleInventory);
        let occupied_port = SupervisorError::Socket(TcpError::Io {
            operation: TcpOperation::Bind,
            kind: ErrorKind::AddrInUse,
        });
        let denied_port = SupervisorError::Socket(TcpError::Io {
            operation: TcpOperation::Bind,
            kind: ErrorKind::PermissionDenied,
        });

        let retry = attempt.retry(lost_inventory, now).unwrap();
        assert_eq!(retry.next_attempt, now + INVENTORY_POLL);
        assert_eq!(retry.deadline, now + AUTOMATIC_LISTEN_WINDOW);
        let retry = retry.retry(occupied_port, retry.next_attempt).unwrap();
        assert_eq!(retry.next_attempt, now + 2 * INVENTORY_POLL);
        assert_eq!(retry.deadline, attempt.deadline);
        assert!(retry.retry(occupied_port, retry.deadline).is_none());
        assert!(retry.retry(denied_port, now).is_none());
        assert!(retry.retry(SupervisorError::CleanupFailed, now).is_none());
        assert!(!is_network_interruption(occupied_port));
        assert!(is_network_interruption(lost_inventory));
    }
}
