#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BackendKind {
    #[default]
    Agy,
    OpenCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelIdFormat {
    Bare,
    ProviderQualified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactPolicy {
    ManualRespawn,
    AutoManaged(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendDescriptor {
    pub kind: BackendKind,
    pub id: &'static str,
    pub display_name: &'static str,
    pub badge: &'static str,
    pub default_provider_id: Option<&'static str>,
    pub supported_modes: &'static [(&'static str, &'static str)],
    pub supported_efforts: &'static [&'static str],
    pub model_id_format: ModelIdFormat,
    pub embeds_effort_in_model_id: bool,
    pub supports_usage_stats: bool,
    pub stats_title: &'static str,
    pub offline_plan_label: &'static str,
    pub compact_policy: CompactPolicy,
}

const STANDARD_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

const AGY_MODES: &[(&str, &str)] = &[
    ("auto", "Autonomous execution"),
    ("plan", "Read-only planning & architecture"),
    ("accept-edits", "Auto-accept file edits"),
];

const OPENCODE_MODES: &[(&str, &str)] = &[
    ("auto", "Autonomous execution (Build agent)"),
    ("plan", "Read-only planning (Plan agent)"),
];

const AGY_DESCRIPTOR: BackendDescriptor = BackendDescriptor {
    kind: BackendKind::Agy,
    id: "agy",
    display_name: "Antigravity",
    badge: "Agy",
    default_provider_id: Some("agy"),
    supported_modes: AGY_MODES,
    supported_efforts: STANDARD_EFFORTS,
    model_id_format: ModelIdFormat::Bare,
    embeds_effort_in_model_id: true,
    supports_usage_stats: false,
    stats_title: " Model Quotas:",
    offline_plan_label: "Antigravity Subscriber (Offline)",
    compact_policy: CompactPolicy::ManualRespawn,
};

const OPENCODE_DESCRIPTOR: BackendDescriptor = BackendDescriptor {
    kind: BackendKind::OpenCode,
    id: "opencode",
    display_name: "OpenCode",
    badge: "OpenCode",
    default_provider_id: None,
    supported_modes: OPENCODE_MODES,
    supported_efforts: STANDARD_EFFORTS,
    model_id_format: ModelIdFormat::ProviderQualified,
    embeds_effort_in_model_id: false,
    supports_usage_stats: true,
    stats_title: " OpenCode Global Stats:",
    offline_plan_label: "OpenCode (Offline)",
    compact_policy: CompactPolicy::AutoManaged(
        "OpenCode compacts conversation context automatically in its engine loop.",
    ),
};

impl BackendDescriptor {
    pub fn requires_qualified_model(&self) -> bool {
        self.model_id_format == ModelIdFormat::ProviderQualified
    }

    pub fn is_model_compatible(&self, model: &str) -> bool {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return false;
        }
        match self.model_id_format {
            ModelIdFormat::ProviderQualified => trimmed.contains('/'),
            ModelIdFormat::Bare => !trimmed.contains('/'),
        }
    }

    pub fn provider_id_for_model<'a>(&self, model_id: &'a str) -> Option<&'a str> {
        match self.model_id_format {
            ModelIdFormat::ProviderQualified => model_id
                .split_once('/')
                .map(|(provider, _)| provider)
                .filter(|provider| !provider.is_empty()),
            ModelIdFormat::Bare => self.default_provider_id,
        }
    }

    pub fn model_belongs_to_provider(&self, model_id: &str, provider_id: &str) -> bool {
        self.provider_id_for_model(model_id) == Some(provider_id)
    }
}

impl BackendKind {
    pub const ALL: &'static [BackendKind] = &[BackendKind::Agy, BackendKind::OpenCode];

    pub const fn descriptor(self) -> &'static BackendDescriptor {
        match self {
            Self::Agy => &AGY_DESCRIPTOR,
            Self::OpenCode => &OPENCODE_DESCRIPTOR,
        }
    }

    pub fn infer_from_model(model: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.descriptor().is_model_compatible(model))
            .unwrap_or_default()
    }

    pub fn as_str(&self) -> &'static str {
        self.descriptor().id
    }

    pub fn display_name(&self) -> &'static str {
        self.descriptor().display_name
    }

    pub fn badge(&self) -> &'static str {
        self.descriptor().badge
    }

    pub fn parse(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "opencode" | "open-code" => Self::OpenCode,
            _ => Self::Agy,
        }
    }

    pub fn normalize_mode(raw: &str) -> Option<&'static str> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some("auto"),
            "plan" => Some("plan"),
            "accept-edits" | "accept_edits" => Some("accept-edits"),
            _ => None,
        }
    }

    pub fn supported_modes(&self) -> &'static [(&'static str, &'static str)] {
        self.descriptor().supported_modes
    }

    pub fn supports_mode(&self, mode: &str) -> bool {
        Self::normalize_mode(mode).is_some_and(|canonical| {
            self.supported_modes()
                .iter()
                .any(|(id, _)| *id == canonical)
        })
    }

    pub fn supported_efforts(&self) -> &'static [&'static str] {
        self.descriptor().supported_efforts
    }

    pub fn sanitize_effort(&self, raw: &str) -> Option<String> {
        let token = raw
            .trim()
            .trim_matches(|ch: char| !ch.is_ascii_alphanumeric())
            .to_ascii_lowercase();
        self.supported_efforts()
            .iter()
            .copied()
            .find(|&effort| effort == token)
            .map(str::to_string)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionKey {
    pub backend: BackendKind,
    pub id: String,
}

impl SessionKey {
    pub fn new(backend: BackendKind, id: impl Into<String>) -> Self {
        Self {
            backend,
            id: id.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BackendKind, SessionKey};

    #[test]
    fn descriptors_cover_all_backends_and_model_compatibility() {
        assert_eq!(BackendKind::ALL.len(), 2);
        let agy = BackendKind::Agy.descriptor();
        let oc = BackendKind::OpenCode.descriptor();

        assert_eq!(agy.id, "agy");
        assert_eq!(agy.badge, "Agy");
        assert!(agy.is_model_compatible("gemini-3.8-flash-high"));
        assert!(!agy.is_model_compatible("opencode-go/deepseek-v4.1-flash"));
        assert_eq!(
            agy.provider_id_for_model("gemini-3.8-flash-high"),
            Some("agy")
        );

        assert_eq!(oc.id, "opencode");
        assert_eq!(oc.badge, "OpenCode");
        assert!(oc.is_model_compatible("opencode-go/deepseek-v4.1-flash"));
        assert!(!oc.is_model_compatible("gemini-3.8-flash-high"));
        assert_eq!(
            oc.provider_id_for_model("opencode-go/deepseek-v4.1-flash"),
            Some("opencode-go")
        );
        assert!(oc.model_belongs_to_provider("opencode-go/deepseek-v4.1-flash", "opencode-go"));
        assert!(!oc.model_belongs_to_provider("opencode-go/deepseek-v4.1-flash", "anthropic"));

        assert_eq!(
            BackendKind::infer_from_model("opencode-go/deepseek-v4.1-flash"),
            BackendKind::OpenCode
        );
        assert_eq!(
            BackendKind::infer_from_model("gemini-3.8-flash-high"),
            BackendKind::Agy
        );

        let key = SessionKey::new(BackendKind::OpenCode, "conv-1");
        assert_eq!(key.backend, BackendKind::OpenCode);
        assert_eq!(key.id, "conv-1");
    }
}
