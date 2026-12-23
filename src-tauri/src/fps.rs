//! What holds back the fps of CS2 on this PC, for the Optimization tab. Only reads: nothing here changes the game or its files.
use crate::steam;
use serde::Serialize;
use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};

#[derive(Debug, Serialize)]
pub struct Fps {
    cpu: String,
    ram: Option<Ram>,
    video: Option<Vec<(&'static str, u32, f64)>>, // setting, level, % of the average fps it costs. None: CS2 never saved them
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Ram { sticks: u32, speed: u32, slow: bool } // speed in MT/s

pub fn read() -> Fps {
    let cpu = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|k| k.get_value::<String, _>("ProcessorNameString")).unwrap_or_default();
    let mut table = vec![0; unsafe { GetSystemFirmwareTable(RSMB, 0, None) } as usize];
    unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut table)) };
    let settings = steam::find_steam().ok().map(|s| s.join(format!(r"userdata\{}\730\local\cfg\cs2_video.txt", steam::my_account())));
    Fps { cpu: cpu.trim().into(), ram: table.get(8..).and_then(ram), video: settings.and_then(|p| std::fs::read_to_string(p).ok()).map(|t| costs(&t)) }
}

/// The memory modules (type 17) in the table the BIOS leaves (SMBIOS).
fn ram(mut table: &[u8]) -> Option<Ram> {
    let (mut sticks, mut speed, mut slow) = (0, 0, false);
    while let Some(&[kind, len, ..]) = table.first_chunk::<4>() {
        let one = table.get(..len as usize).filter(|o| o.len() >= 4)?;
        let word = |at: usize| one.get(at..at + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
        if kind == 17 && word(0x0c) != 0 { // 0: an empty slot
            sticks += 1;
            speed = if word(0x20) > 0 { word(0x20) } else { word(0x15) };
            slow |= matches!((one.get(0x12), speed), (Some(26), 1..3000) | (Some(34), 1..5200)); // DDR4 and DDR5 without XMP or EXPO
        }
        // its texts come after it, until two zeros
        let end = table[one.len()..].windows(2).position(|w| w == [0, 0])?;
        table = &table[one.len() + end + 2..];
    }
    (sticks > 0).then_some(Ram { sticks, speed, slow })
}

/// Of the video settings of CS2, the ones that cost fps, with what 9Erza measured on a 7800X3D and a 9070 XT
/// (github.com/9Erza/CS2-Optimization-Guide). What costs 1.5% or less is left out.
fn costs(text: &str) -> Vec<(&'static str, u32, f64)> {
    let level = |name: &str| text.lines().find_map(|l| {
        let mut parts = l.split('"').skip(1).step_by(2);
        (parts.next()?.strip_prefix("setting.")? == name).then(|| parts.next()?.parse::<u32>().ok())?
    }).unwrap_or(0);
    const COSTS: [(&str, &str, &[(u32, f64)]); 5] = [
        ("vsync", "mat_vsync", &[(1, 0.0)]), // no number: it holds the fps at the rate of the monitor
        ("msaa", "msaa_samples", &[(2, 4.0), (4, 6.0), (8, 12.0)]),
        ("shadows", "videocfg_shadow_quality", &[(1, 2.0), (2, 5.0), (3, 10.0)]),
        ("particles", "videocfg_particle_detail", &[(1, 4.0), (2, 4.0), (3, 10.0)]),
        ("textures", "videocfg_texture_detail", &[(1, 3.0), (2, 5.5)]),
    ];
    COSTS.iter().filter_map(|(id, name, all)| {
        let now = level(name);
        all.iter().find(|c| c.0 == now).map(|c| (*id, now, c.1))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_memory_and_the_settings() {
        let stick = |size: u16, kind: u8, speed: u16| {
            let mut b = [0u8; 0x22];
            (b[0], b[1], b[0x12]) = (17, 0x22, kind);
            b[0x0c..0x0e].copy_from_slice(&size.to_le_bytes());
            b[0x20..].copy_from_slice(&speed.to_le_bytes());
            [&b[..], b"Kingston\0\0"].concat()
        };
        let other = [&[1u8, 5, 0, 0, 9][..], &[0, 0]].concat();
        assert_eq!(ram(&[other.clone(), stick(16384, 26, 3200), stick(0, 26, 0), stick(16384, 26, 3200), other].concat()), Some(Ram { sticks: 2, speed: 3200, slow: false }));
        assert!(ram(&stick(8192, 26, 2133)).unwrap().slow && ram(&[17, 200, 0, 0]).is_none() && ram(&[0; 40]).is_none());
        let text = "\"video.cfg\"\n{\n\t\"setting.msaa_samples\"\t\t\"8\"\n\t\"setting.mat_vsync\"\t\t\"0\"\n\t\"setting.videocfg_shadow_quality\"\t\t\"1\"\n}";
        assert_eq!(costs(text), [("msaa", 8, 12.0), ("shadows", 1, 2.0)]);
    }

    /// Only reads what this PC says: cargo test real_fps -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_fps() {
        eprintln!("{:?}", read());
    }
}
