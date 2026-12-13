//! The graphics adapters wgpu can see, for `atlas doctor` (SDD 18.7).

/// One adapter as the system reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterReport {
    pub name: String,
    /// `vulkan`, `metal`, `dx12`, `gl`, and so on.
    pub backend: String,
    /// `discrete`, `integrated`, `virtual`, `software` or `other`.
    pub device_type: String,
    pub driver: String,
    /// Whether low-power mode switches on for this adapter (SDD 17.3).
    pub weak: bool,
}

fn device_type_name(t: wgpu::DeviceType) -> &'static str {
    match t {
        wgpu::DeviceType::DiscreteGpu => "discrete",
        wgpu::DeviceType::IntegratedGpu => "integrated",
        wgpu::DeviceType::VirtualGpu => "virtual",
        wgpu::DeviceType::Cpu => "software",
        wgpu::DeviceType::Other => "other",
    }
}

/// The report for one adapter's info.
#[must_use]
pub fn report_of(info: &wgpu::AdapterInfo) -> AdapterReport {
    let driver = [info.driver.as_str(), info.driver_info.as_str()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    AdapterReport {
        name: info.name.clone(),
        backend: format!("{:?}", info.backend).to_ascii_lowercase(),
        device_type: device_type_name(info.device_type).to_owned(),
        driver,
        weak: crate::low_power::detect(info).is_some(),
    }
}

/// Every adapter on every backend this system offers. Empty when there is
/// none (no GPU and no software renderer). Opens no window and no device.
#[must_use]
pub fn describe_adapters() -> Vec<AdapterReport> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    adapters.iter().map(|a| report_of(&a.get_info())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describing_adapters_does_not_panic() {
        // Whatever the machine has, including nothing.
        for a in describe_adapters() {
            assert!(!a.backend.is_empty());
        }
    }

    #[test]
    fn a_software_adapter_is_weak() {
        let info = wgpu::AdapterInfo {
            device_type: wgpu::DeviceType::Cpu,
            ..wgpu::AdapterInfo::new(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan)
        };
        let r = report_of(&info);
        assert_eq!(r.device_type, "software");
        assert!(r.weak);
    }
}
