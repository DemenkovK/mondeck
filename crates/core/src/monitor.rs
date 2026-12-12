//! Identity of a physical monitor.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Stable identifier of the monitor on this machine and this connector.
    pub key: String,
    /// EDID manufacturer and product code, e.g. `GSM77D4`. The same monitor
    /// reports a different product code on each of its inputs.
    pub hardware_id: Option<String>,
    /// Name from the EDID, e.g. `LG ULTRAWIDE`.
    pub name: Option<String>,
    /// Description from the operating system, e.g. `Generic PnP Monitor`.
    pub description: String,
    pub serial: Option<String>,
    pub primary: bool,
}

impl MonitorInfo {
    /// The most specific name available.
    pub fn display_name(&self) -> &str {
        if let Some(name) = self.name.as_deref().filter(|name| !name.is_empty()) {
            name
        } else if !self.description.is_empty() {
            &self.description
        } else {
            "Monitor"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_prefers_the_edid_name() {
        let mut info = MonitorInfo {
            name: Some("LG ULTRAWIDE".to_owned()),
            description: "Generic PnP Monitor".to_owned(),
            ..MonitorInfo::default()
        };
        assert_eq!(info.display_name(), "LG ULTRAWIDE");
        info.name = Some(String::new());
        assert_eq!(info.display_name(), "Generic PnP Monitor");
        info.description.clear();
        assert_eq!(info.display_name(), "Monitor");
    }
}
