//! Volume, outputs, and how loud it is right now.
#![allow(non_snake_case, reason = "interfaces of Windows keep their names")]

use super::{Event, Tx, com, thread};
use std::ffi::c_void;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::core::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub volume: f32,
    pub mute: bool,
    /// Identifier and name of each output.
    pub outputs: Vec<(String, String)>,
    pub current: String,
}

impl Sound {
    pub fn name(&self) -> &str {
        self.outputs.iter().find(|o| o.0 == self.current).map_or("No output", |o| &o.1)
    }
}

pub enum Do {
    Volume(f32),
    Mute(bool),
    Output(String),
}

/// How Windows' own settings choose the output. Only the last method but one is used.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    unsafe fn GetMixFormat(&self) -> HRESULT;
    unsafe fn GetDeviceFormat(&self) -> HRESULT;
    unsafe fn ResetDeviceFormat(&self) -> HRESULT;
    unsafe fn SetDeviceFormat(&self) -> HRESULT;
    unsafe fn GetProcessingPeriod(&self) -> HRESULT;
    unsafe fn SetProcessingPeriod(&self) -> HRESULT;
    unsafe fn GetShareMode(&self) -> HRESULT;
    unsafe fn SetShareMode(&self) -> HRESULT;
    unsafe fn GetPropertyValue(&self) -> HRESULT;
    unsafe fn SetPropertyValue(&self) -> HRESULT;
    unsafe fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    unsafe fn SetEndpointVisibility(&self) -> HRESULT;
}

const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

struct Out {
    id: String,
    volume: IAudioEndpointVolume,
    meter: IAudioMeterInformation,
}

unsafe fn text(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

unsafe fn current(all: &IMMDeviceEnumerator) -> Result<String> {
    unsafe { Ok(text(all.GetDefaultAudioEndpoint(eRender, eMultimedia)?.GetId()?)) }
}

unsafe fn grab(all: &IMMDeviceEnumerator) -> Result<Out> {
    unsafe {
        let device = all.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        Ok(Out { id: text(device.GetId()?), volume: device.Activate(CLSCTX_ALL, None)?, meter: device.Activate(CLSCTX_ALL, None)? })
    }
}

unsafe fn outputs(all: &IMMDeviceEnumerator) -> Result<Vec<(String, String)>> {
    unsafe {
        let list = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..list.GetCount()?)
            .map(|i| {
                let d = list.Item(i)?;
                let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
                Ok((text(d.GetId()?), name))
            })
            .collect()
    }
}

/// The level arrives thirty times a second while something can be heard and moves the waves,
/// and rests otherwise.
pub fn start(tx: Tx) -> mpsc::Sender<Do> {
    let (send, orders) = mpsc::channel();
    thread("sound", move || unsafe {
        com();
        let Ok(all) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return };
        let mut out = grab(&all).ok();
        let mut last = Sound::default();
        // Never yet. A moment before the computer started cannot be written down.
        let (mut heard, mut checked, mut listed): (Option<Instant>, Option<Instant>, Option<Instant>) = (None, None, None);
        let since = |t: Option<Instant>| t.map_or(Duration::MAX, |t| t.elapsed());
        let mut list = vec![];
        loop {
            // It does not matter how loud a game is, which has the screen to itself.
            let awake = since(heard) < Duration::from_millis(3200) && crate::sea::listens();
            let order = match orders.recv_timeout(Duration::from_millis(if awake { 33 } else { 180 })) {
                Ok(o) => Some(o),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            };
            let mut again = order.is_some();
            // Of a whole swipe on the slider only the end counts.
            let mut order = order;
            while let Some(Do::Volume(_)) = order
                && let Ok(next) = orders.try_recv()
            {
                order = Some(next);
            }
            match (order.filter(|_| !super::desk::looking_only()), &out) {
                (Some(Do::Volume(v)), Some(o)) => {
                    _ = o.volume.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                    if v > 0.0 {
                        _ = o.volume.SetMute(false, std::ptr::null());
                    }
                }
                (Some(Do::Mute(m)), Some(o)) => _ = o.volume.SetMute(m, std::ptr::null()),
                (Some(Do::Output(id)), _) => {
                    if let Ok(p) = CoCreateInstance::<_, IPolicyConfig>(&POLICY, None, CLSCTX_ALL) {
                        let id = super::wide(&id);
                        for role in [eConsole, eMultimedia, eCommunications] {
                            _ = p.SetDefaultEndpoint(id.ptr(), role);
                        }
                    }
                    listed = None;
                }
                _ => {}
            }
            let level = out.as_ref().and_then(|o| o.meter.GetPeakValue().ok()).unwrap_or(0.0);
            if level > 0.002 {
                heard = Some(Instant::now());
            }
            // Mostly the waves take it, and the bar need not even know.
            if (awake || level > 0.002) && !crate::sea::hear(level) && tx.send_blocking(Event::Level(level)).is_err() {
                return;
            }
            again |= since(checked) > Duration::from_millis(350);
            if !again {
                continue;
            }
            checked = Some(Instant::now());
            if current(&all).ok() != out.as_ref().map(|o| o.id.clone()) {
                out = grab(&all).ok();
                listed = None;
            }
            if since(listed) > Duration::from_secs(5) {
                listed = Some(Instant::now());
                list = outputs(&all).unwrap_or_default();
            }
            let now = Sound {
                volume: out.as_ref().and_then(|o| o.volume.GetMasterVolumeLevelScalar().ok()).unwrap_or(0.0),
                mute: out.as_ref().and_then(|o| o.volume.GetMute().ok()).is_some_and(|m| m.as_bool()),
                outputs: list.clone(),
                current: out.as_ref().map(|o| o.id.clone()).unwrap_or_default(),
            };
            if now != last {
                last = now.clone();
                _ = tx.send_blocking(Event::Sound(now));
            }
        }
    });
    send
}
