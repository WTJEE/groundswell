//! What is playing, in whichever program.

use super::{Event, Pixels, Tx, com, thread};
use image::imageops;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use windows::Media::Control::*;
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::core::Result;

#[derive(Clone)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub cover: Option<Pixels>,
    pub playing: bool,
    /// Seconds, as of `at`.
    pub position: f64,
    pub length: f64,
    pub at: Instant,
}

impl Media {
    pub fn now(&self) -> f64 {
        (self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 }).min(self.length.max(0.0))
    }
}

pub enum Do {
    Toggle,
    Next,
    Back,
    Seek(f64),
    /// Something changed; look again.
    Look,
}

type Session = GlobalSystemMediaTransportControlsSession;

fn cover(r: &IRandomAccessStreamReference) -> Option<Pixels> {
    let stream = r.OpenReadAsync().ok()?.join().ok()?;
    let n = stream.Size().ok()?.min(12_000_000) as u32;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(n).ok()?.join().ok()?;
    let mut bytes = vec![0; n as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    let p = image::load_from_memory(&bytes).ok()?;
    let side = p.width().min(p.height());
    let p = p.crop_imm((p.width() - side) / 2, (p.height() - side) / 2, side, side).to_rgba8();
    let mut p = imageops::resize(&p, 192, 192, imageops::FilterType::CatmullRom);
    p.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Pixels { w: 192, h: 192, bgra: Arc::new(p.into_raw()) })
}

fn read(s: &Session, last: &mut Option<(String, String, Option<Pixels>)>) -> Result<Media> {
    let about = s.TryGetMediaPropertiesAsync()?.join()?;
    let (title, artist) = (about.Title()?.to_string(), about.Artist()?.to_string());
    let app = s.SourceAppUserModelId()?.to_string();
    let key = format!("{app}\n{title}\n{artist}");
    // The picture often arrives a moment after the title.
    if !matches!(last, Some((k, _, Some(_))) if *k == key) {
        *last = Some((key, title.clone(), about.Thumbnail().ok().and_then(|t| cover(&t))));
    }
    let info = s.GetPlaybackInfo()?;
    let line = s.GetTimelineProperties()?;
    let seconds = |t: windows::Foundation::TimeSpan| t.Duration as f64 / 1e7;
    let playing = info.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    // The position is as old as the program's last report.
    let clock = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    let clock = ((clock.dwHighDateTime as i64) << 32) + clock.dwLowDateTime as i64;
    let age = ((clock - line.LastUpdatedTime()?.UniversalTime) as f64 / 1e7).clamp(0.0, 36_000.0);
    Ok(Media {
        title,
        artist,
        cover: last.as_ref().and_then(|l| l.2.clone()),
        playing,
        position: seconds(line.Position()?) + if playing { age } else { 0.0 },
        length: seconds(line.EndTime()?),
        at: Instant::now(),
    })
}

/// The one Windows considers current, unless only another one plays.
fn choose(all: &GlobalSystemMediaTransportControlsSessionManager) -> Option<Session> {
    let plays = |s: &Session| s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    let current = all.GetCurrentSession().ok();
    if current.as_ref().is_some_and(plays) {
        return current;
    }
    all.GetSessions().ok().and_then(|l| l.into_iter().find(plays)).or(current)
}

pub fn start(tx: Tx) -> mpsc::Sender<Do> {
    let (send, orders) = mpsc::channel();
    let look = send.clone();
    thread("media", move || {
        com();
        let Ok(all) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|r| r.join()) else { return };
        let mut last = None;
        let mut told: Option<(String, bool, f64, bool)> = None;
        let (l1, l2) = (look.clone(), look.clone());
        _ = all.SessionsChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            _ = l1.send(Do::Look);
            Ok(())
        }));
        _ = all.CurrentSessionChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            _ = l2.send(Do::Look);
            Ok(())
        }));
        drop(look);
        loop {
            let s = choose(&all);
            let now = s.as_ref().and_then(|s| read(s, &mut last).ok()).filter(|m| !m.title.is_empty());
            // Only news are worth a new picture: a title, a pause, a jump.
            let key = now.as_ref().map(|m| (format!("{}{}{}", m.title, m.artist, m.length), m.playing, m.position, m.cover.is_some()));
            let same = match (&key, &told) {
                (Some(a), Some(b)) => a.0 == b.0 && a.1 == b.1 && a.3 == b.3 && (a.2 - b.2).abs() < 1.6,
                (None, None) => true,
                _ => false,
            };
            // Where it should be at the next look, if nothing happens.
            let wait = if now.is_some() { 1.0 } else { 3.0 };
            told = key.map(|k| (k.0, k.1, k.2 + if k.1 { wait } else { 0.0 }, k.3));
            if !same && tx.send_blocking(Event::Media(now)).is_err() {
                return;
            }
            match orders.recv_timeout(Duration::from_secs_f64(wait)) {
                Ok(o) => {
                    if let Some(s) = &s {
                        _ = match o {
                            Do::Look => Ok(true),
                            _ if super::desk::looking_only() => Ok(true),
                            Do::Toggle => s.TryTogglePlayPauseAsync().and_then(|r| r.join()),
                            Do::Next => s.TrySkipNextAsync().and_then(|r| r.join()),
                            Do::Back => s.TrySkipPreviousAsync().and_then(|r| r.join()),
                            Do::Seek(t) => s.TryChangePlaybackPositionAsync((t * 1e7) as i64).and_then(|r| r.join()),
                        };
                    }
                    std::thread::sleep(Duration::from_millis(120));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
        }
    });
    send
}
