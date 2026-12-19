use serde::{Deserialize, Serialize};
use std::{fs, io, path::PathBuf};
use winreg::{RegKey, enums::*};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub pos: Option<(i32, i32)>,
    pub scale: i32,
    pub size: i32,
    pub font: String,
    pub bold: bool,
    pub labels: [String; 6],
    pub icons: [String; 6],
    pub label: String,
    pub accent: String,
    pub frost: i32,
    pub tint: i32,
    pub refraction: i32,
    pub saturation: i32,
    pub acrylic: i32,
    pub wash: String,
    pub opacity: i32,
    pub radius: i32,
    pub rim: i32,
    pub glass: bool,
    pub topmost: bool,
    pub hide: bool,
    pub locked: bool,
    pub startup: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            pos: None,
            scale: 100,
            size: 14,
            font: "Microsoft YaHei UI".into(),
            bold: true,
            labels: [
                "CPU利用:",
                "CPU温度:",
                "内存:",
                "显卡利用:",
                "显卡温度:",
                "显存:",
            ]
            .map(str::to_owned),
            icons: Default::default(),
            label: "#F8FAFF".into(),
            accent: "#56FFBC".into(),
            frost: 50,
            tint: 58,
            refraction: 63,
            saturation: 54,
            acrylic: 6,
            wash: "#0A0B12".into(),
            opacity: 32,
            radius: 17,
            rim: 80,
            glass: true,
            topmost: false,
            hide: true,
            locked: false,
            startup: false,
        }
    }
}
pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("GlassPulse")
}
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "GlassPulse";
fn command() -> io::Result<String> {
    Ok(format!(
        "\"{}\" --silent",
        std::env::current_exe()?.display()
    ))
}
pub fn startup(on: bool) -> io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    if on {
        key.set_value(NAME, &command()?)
    } else {
        match key.delete_value(NAME) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }
}
impl Config {
    pub fn load() -> Self {
        let mut cfg: Self = fs::read(dir().join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg.startup = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN)
            .and_then(|k| k.get_value::<String, _>(NAME))
            .is_ok_and(|v| Some(v) == command().ok());
        cfg
    }
    pub fn normalize(&mut self) {
        self.scale = self.scale.clamp(50, 220);
        self.size = self.size.clamp(9, 32);
        self.radius = self.radius.clamp(0, 50);
        for v in [
            &mut self.frost,
            &mut self.tint,
            &mut self.refraction,
            &mut self.saturation,
            &mut self.acrylic,
            &mut self.opacity,
            &mut self.rim,
        ] {
            *v = (*v).clamp(0, 100)
        }
        let d = Self::default();
        for (s, fallback) in [
            (&mut self.accent, d.accent),
            (&mut self.label, d.label),
            (&mut self.wash, d.wash),
        ] {
            if s.len() != 7
                || !s.starts_with('#')
                || !s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            {
                *s = fallback
            }
        }
        for (s, max) in self
            .labels
            .iter_mut()
            .map(|v| (v, 20))
            .chain(self.icons.iter_mut().map(|v| (v, 8)))
            .chain([(&mut self.font, 100)])
        {
            *s = s.chars().filter(|c| !c.is_control()).take(max).collect()
        }
        if self.font.trim().is_empty() {
            self.font = d.font
        }
    }
    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(dir())?;
        let tmp = dir().join("settings.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, dir().join("settings.json"))
    }
    pub fn glass_options(&self, dpi: f32) -> rf_glass::GlassOptions {
        rf_glass::GlassOptions {
            dark: true,
            cut_corners: true,
            radius_px: Some(self.radius as f32 * dpi * self.scale as f32 / 100.),
            shape: None,
            shadow: None,
        }
    }
    pub fn apply_glass(&self, id: isize, dpi: f32) {
        if !self.glass {
            rf_glass::detach(id);
            return;
        }
        rf_glass::set_look(rf_glass::LookParams {
            frost: self.frost as f32,
            tint: self.tint as f32,
            refraction: self.refraction as f32,
            saturation: self.saturation as f32,
        });
        rf_glass::attach_with(id, self.glass_options(dpi));
        rf_glass::set_effects(
            id,
            rf_glass::GlassEffects {
                acrylic: self.acrylic as f32 / 100.,
                rim_edges: [self.rim as f32 / 100.; 4],
                ..Default::default()
            },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings() {
        let mut c: Config =
            serde_json::from_str(r##"{"scale":-5,"label":"#测试","size":320}"##).unwrap();
        c.normalize();
        assert_eq!((c.scale, c.size), (50, 32));
        assert_eq!(c.label, Config::default().label);
        assert!(!c.topmost);
        c.topmost = true;
        assert_eq!(
            c,
            serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap()
        )
    }
}
