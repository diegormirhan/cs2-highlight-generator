//! The sound of one program (or of everything but this app) or of the microphone, captured by Windows itself: no driver,
//! nothing in the game.
use crate::config::{err, Res};
use std::io::Write;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::core::{implement, Interface, Ref};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, BLOB, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

pub const RATE: usize = 48000;

/// Seconds on the clock Windows stamps the sound with.
pub fn clock() -> f64 {
    let (mut count, mut per_second) = (0, 1);
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut per_second);
    }
    count as f64 / per_second as f64
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Ready(std::sync::mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Source {
    Program(u32), // and what it starts
    AllBut(u32),
    Microphone, // the default one of Windows
}

fn open(source: Source) -> Res<IAudioClient> {
    unsafe {
        let (pid, everything_else) = match source {
            Source::Program(pid) => (pid, false),
            Source::AllBut(pid) => (pid, true),
            Source::Microphone => {
                let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(err)?;
                return devices.GetDefaultAudioEndpoint(eCapture, eConsole).and_then(|d| d.Activate(CLSCTX_ALL, None)).map_err(err);
            }
        };
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: if everything_else { PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE } else { PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE },
                },
            },
        };
        let mut blob = ManuallyDrop::new(PROPVARIANT::default()); // points to `params`: must not be freed by Windows
        let inner = &mut *blob.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB { cbSize: size_of_val(&params) as u32, pBlobData: &mut params as *mut _ as *mut u8 };
        let (done, wait) = std::sync::mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Ready(done).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*blob), &handler).map_err(err)?;
        wait.recv_timeout(std::time::Duration::from_secs(5)).map_err(err)?;
        let (mut code, mut client) = (windows::core::HRESULT(0), None);
        op.GetActivateResult(&mut code, &mut client).map_err(err)?;
        code.ok().map_err(err)?;
        client.ok_or(tr!("Windows did not give access to the sound.", "O Windows não liberou o som."))?.cast().map_err(err)
    }
}

/// Writes 16-bit stereo to `out` until `stop` or until it closes. Sample n belongs to the moment `zero + n / RATE`:
/// silence fills the gaps, so sound and picture never drift apart. `mute`: called at once if there will be only silence.
pub fn pump(source: Source, zero: f64, mut out: impl Write, stop: &AtomicBool, mute: &dyn Fn(&str)) -> Res<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let client = open(source);
        let event = CreateEventW(None, false, false, None).map_err(err)?;
        let format = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
        let capture = client.and_then(|c| {
            let loopback = if source == Source::Microphone { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK };
            let flags = loopback | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None).map_err(err)?;
            c.SetEventHandle(event).map_err(err)?;
            let capture: IAudioCaptureClient = c.GetService().map_err(err)?;
            c.Start().map_err(err)?;
            Ok((c, capture))
        });
        let problem = capture.as_ref().err().cloned();
        if let Some(e) = &problem {
            mute(e);
        }
        let mut written = 0usize;
        let index = |t: f64| ((t - zero).max(0.0) * RATE as f64) as usize;
        let silence = |out: &mut dyn Write, written: &mut usize, to: usize| -> std::io::Result<()> {
            while *written < to {
                let n = (to - *written).min(RATE / 10);
                out.write_all(&vec![0; n * 4])?;
                *written += n;
            }
            Ok(())
        };
        while !stop.load(Relaxed) {
            if problem.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(50)); // the video goes on, mute
            } else {
                WaitForSingleObject(event, 50);
            }
            if let Ok((_, capture)) = &capture {
                while capture.GetNextPacketSize().is_ok_and(|n| n > 0) {
                    let (mut data, mut frames, mut flags, mut stamp) = (std::ptr::null_mut(), 0, 0, 0);
                    if capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut stamp)).is_err() {
                        break;
                    }
                    let unstamped = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0; // some microphones
                    let at = if unstamped { written } else { index(stamp as f64 / 1e7) };
                    let mut bytes = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 { vec![0; frames as usize * 4] } else { std::slice::from_raw_parts(data, frames as usize * 4).to_vec() };
                    let _ = capture.ReleaseBuffer(frames);
                    let slack = RATE / 33; // 30 ms
                    if at > written + slack && silence(&mut out, &mut written, at).is_err() {
                        return Ok(());
                    } else if written > at + slack {
                        bytes.drain(..((written - at) * 4).min(bytes.len()));
                    }
                    if out.write_all(&bytes).is_err() {
                        return Ok(()); // the recorder closed
                    }
                    written += bytes.len() / 4;
                }
            }
            if silence(&mut out, &mut written, index(clock() - 0.25)).is_err() {
                return Ok(());
            }
        }
        if let Ok((client, _)) = &capture {
            let _ = client.Stop();
        }
        let _ = CloseHandle(event);
        problem.map_or(Ok(()), Err)
    }
}
