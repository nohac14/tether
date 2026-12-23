//! Only the worker waits for UAC. All reactor-side waits are zero-time polls.
#![allow(unsafe_code)]

use super::{CANCELLED, FAILED};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_CANCELLED, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CreateEventW, GetExitCodeProcess, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{HSTRING, PCWSTR, w};

type ResultOf<T> = Result<T, &'static str>;
static BUSY: AtomicBool = AtomicBool::new(false);

struct Reservation;

impl Drop for Reservation {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

pub(super) struct Worker {
    ready: OwnedHandle,
    stop: OwnedHandle,
    committed: OwnedHandle,
    launch: Option<JoinHandle<ResultOf<OwnedHandle>>>,
    process: Option<OwnedHandle>,
}

fn handle(value: &OwnedHandle) -> HANDLE {
    HANDLE(value.as_raw_handle())
}

fn event(nonce: u128, kind: &str) -> ResultOf<OwnedHandle> {
    let name = HSTRING::from(format!("Local\\TetherFirewall-{nonce:032x}-{kind}"));
    // SAFETY: the name lives through creation. Each returned handle is owned once.
    unsafe {
        let raw = CreateEventW(None, true, false, &name).map_err(|_| FAILED)?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let owned = OwnedHandle::from_raw_handle(raw.0);
        if exists {
            return Err(FAILED);
        }
        Ok(owned)
    }
}

impl Worker {
    #[cfg(test)]
    pub(super) fn inert() -> Self {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).unwrap();
        let nonce = u128::from_ne_bytes(bytes);
        Self {
            ready: event(nonce, "ready").unwrap(),
            stop: event(nonce, "stop").unwrap(),
            committed: event(nonce, "commit").unwrap(),
            launch: None,
            process: None,
        }
    }

    pub(super) fn begin(parameters: String, nonce: u128) -> ResultOf<Self> {
        if BUSY.swap(true, Ordering::AcqRel) {
            return Err("Finish the current Windows prompt first.");
        }
        let guard = Reservation;
        let ready = event(nonce, "ready")?;
        let stop = event(nonce, "stop")?;
        let committed = event(nonce, "commit")?;
        let launch = std::thread::Builder::new()
            .name("tether-firewall".into())
            .spawn(move || {
                let _guard = guard;
                launch_task(&parameters)
            })
            .map_err(|_| FAILED)?;
        Ok(Self {
            ready,
            stop,
            committed,
            launch: Some(launch),
            process: None,
        })
    }

    pub(super) fn ready(&self) -> bool {
        // SAFETY: the owned event remains open for this nonblocking wait.
        self.process.is_some()
            && unsafe { WaitForSingleObject(handle(&self.ready), 0) == WAIT_OBJECT_0 }
    }
    pub(super) fn cancel(&self) {
        // SAFETY: this is the private, live manual-reset stop event.
        let _ = unsafe { SetEvent(handle(&self.stop)) };
    }
    pub(super) fn commit(&self) -> ResultOf<()> {
        // SAFETY: this is the private, live manual-reset commit event.
        unsafe { SetEvent(handle(&self.committed)) }.map_err(|_| FAILED)
    }
    pub(super) fn finished(&mut self) -> Option<ResultOf<u32>> {
        if self.launch.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.launch.take()?.join().unwrap_or(Err(FAILED)) {
                Ok(process) => self.process = Some(process),
                Err(message) => return Some(Err(message)),
            }
        }
        let process = handle(self.process.as_ref()?);
        // SAFETY: the process handle remains owned by self. Read the exit
        // code only after termination and only through a valid out-pointer.
        unsafe {
            match WaitForSingleObject(process, 0) {
                WAIT_TIMEOUT => None,
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    Some(
                        GetExitCodeProcess(process, &raw mut code)
                            .map(|()| code)
                            .map_err(|_| FAILED),
                    )
                }
                _ => Some(Err(FAILED)),
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn launch_task(parameters: &str) -> ResultOf<OwnedHandle> {
    let mut directory = [0u16; 512];
    // SAFETY: the Windows binding receives the full writable buffer length.
    let length = unsafe { GetSystemDirectoryW(Some(&mut directory)) } as usize;
    if length == 0 || length >= directory.len() {
        return Err(FAILED);
    }
    let system = String::from_utf16(&directory[..length]).map_err(|_| FAILED)?;
    let exe = HSTRING::from(format!(r"{system}\WindowsPowerShell\v1.0\powershell.exe"));
    let cwd = HSTRING::from(system);
    let args = HSTRING::from(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: u32::try_from(size_of::<SHELLEXECUTEINFOW>()).map_err(|_| FAILED)?,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: PCWSTR(cwd.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: dedicated thread, balanced COM lifetime and live UTF-16
    // buffers through synchronous shell activation. Only a process handle
    // returned by SEE_MASK_NOCLOSEPROCESS transfers to the caller.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|_| FAILED)?;
        let result = ShellExecuteExW(&raw mut info);
        CoUninitialize();
        result.map_err(|e| {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                CANCELLED
            } else {
                FAILED
            }
        })?;
        if info.hProcess.is_invalid() {
            return Err(FAILED);
        }
        Ok(OwnedHandle::from_raw_handle(info.hProcess.0))
    }
}
