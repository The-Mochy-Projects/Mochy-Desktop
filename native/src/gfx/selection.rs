// GPU choice belongs to this computer. It must be readable before the library opens.
use super::Gpu;
use std::{fs, io, path::PathBuf};

fn path() -> PathBuf {
    mochy_core::profiles::home_dir().join("gpu.txt")
}

fn key(info: &wgpu::AdapterInfo) -> String {
    format!("{:?}/{:x}/{:x}/{}/{}", info.backend, info.vendor, info.device, info.device_pci_bus_id, info.name)
}

pub(super) fn saved() -> String {
    fs::read_to_string(path()).unwrap_or_default()
}

pub(super) fn candidates(instance: &wgpu::Instance, surface: &wgpu::Surface<'_>, backends: wgpu::Backends) -> Vec<wgpu::Adapter> {
    pollster::block_on(instance.enumerate_adapters(backends))
        .into_iter()
        .filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu && a.is_surface_supported(surface))
        .collect()
}

pub(super) fn preferred(instance: &wgpu::Instance, surface: &wgpu::Surface<'_>, backends: wgpu::Backends, choice: &str) -> Option<wgpu::Adapter> {
    candidates(instance, surface, backends).into_iter().find(|a| key(&a.get_info()) == choice)
}

#[derive(Default)]
pub(crate) struct Graphics {
    pub active: String,
    pub choices: Vec<(String, String)>,
    pub selected: String,
    original: String,
}

impl Graphics {
    pub fn new(gpu: &Gpu, surface: &wgpu::Surface<'_>) -> Self {
        let info = gpu.adapter.get_info();
        let active = format!("{} · {:?}", info.name, info.backend);
        let mut choices = vec![(String::new(), "Automatic".into())];
        for adapter in candidates(&gpu.instance, surface, info.backend.into()) {
            let candidate = adapter.get_info();
            let id = key(&candidate);
            if !choices.iter().any(|(k, _)| k == &id) {
                choices.push((id, candidate.name));
            }
        }
        let selected = saved();
        let original = if selected == key(&info) { selected.clone() } else { String::new() };
        Self { active, choices, selected, original }
    }

    pub fn headless(gpu: &Gpu) -> Self {
        let info = gpu.adapter.get_info();
        Self {
            active: format!("{} · {:?}", info.name, info.backend),
            choices: vec![(String::new(), "Automatic".into()), (key(&info), info.name)],
            ..Self::default()
        }
    }

    pub fn note(&self) -> &'static str {
        if !self.selected.is_empty() && !self.choices.iter().any(|(id, _)| id == &self.selected) {
            "Saved GPU unavailable. Using automatic selection."
        } else if self.selected != self.original {
            "Restart Mochy to apply your GPU choice."
        } else {
            "Automatic prioritizes smooth rendering."
        }
    }

    pub fn select(&mut self, id: String) -> io::Result<()> {
        fs::write(path(), &id)?;
        self.selected = id;
        Ok(())
    }
}
