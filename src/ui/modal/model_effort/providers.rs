use crate::config::BackendKind;

use super::{ModelEffortStep, ModelItem};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderItem {
    pub id: String,
    pub name: String,
    pub count: usize,
    pub backend: BackendKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListEntry {
    Provider(usize),
    Model { backend: BackendKind, index: usize },
}

impl super::ModelEffortModal {
    pub(crate) fn rebuild_providers(&mut self) {
        let mut providers: Vec<ProviderItem> = Vec::new();
        for &backend in BackendKind::ALL {
            let desc = backend.descriptor();
            let pool = self.model_pool(backend);
            if let Some(default_id) = desc.default_provider_id {
                providers.push(ProviderItem {
                    id: default_id.to_string(),
                    name: crate::ui::labels::provider_display_name(default_id),
                    count: pool.len(),
                    backend,
                });
                continue;
            }
            for model in pool {
                let id = desc
                    .provider_id_for_model(&model.id)
                    .unwrap_or(&model.id)
                    .to_string();
                if let Some(existing) = providers.iter_mut().find(|item| item.id == id) {
                    existing.count += 1;
                } else {
                    providers.push(ProviderItem {
                        name: crate::ui::labels::provider_display_name(&id),
                        id,
                        count: 1,
                        backend,
                    });
                }
            }
        }
        providers.sort_by(|a, b| {
            let a_default = a.backend.descriptor().default_provider_id.is_some();
            let b_default = b.backend.descriptor().default_provider_id.is_some();
            (!a_default, a.id.as_str()).cmp(&(!b_default, b.id.as_str()))
        });
        self.providers = providers;
    }

    pub(crate) fn model_pool(&self, backend: BackendKind) -> &[ModelItem] {
        self.pools.get(&backend).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn models_for_backend(&self, backend: BackendKind) -> &[ModelItem] {
        self.model_pool(backend)
    }

    pub fn scoped_models(&self) -> Vec<&ModelItem> {
        let desc = self.backend.descriptor();
        let pool = self.model_pool(self.backend);
        if desc.requires_qualified_model() {
            if let Some(ref provider) = self.provider {
                return pool
                    .iter()
                    .filter(|model| desc.model_belongs_to_provider(&model.id, provider))
                    .collect();
            }
        }
        pool.iter().collect()
    }

    pub(crate) fn visible_entries(&self) -> Vec<ListEntry> {
        if self.showing_providers() {
            return (0..self.providers.len()).map(ListEntry::Provider).collect();
        }
        if self.searching() {
            let query = self.query.trim();
            let mut entries = Vec::new();
            for &backend in BackendKind::ALL {
                for (index, model) in self.model_pool(backend).iter().enumerate() {
                    if Self::matches_query(model, query) {
                        entries.push(ListEntry::Model { backend, index });
                    }
                }
            }
            entries.sort_by(|a, b| {
                let name_a = match a {
                    ListEntry::Model { backend, index } => &self.model_pool(*backend)[*index].name,
                    ListEntry::Provider(_) => unreachable!(),
                };
                let name_b = match b {
                    ListEntry::Model { backend, index } => &self.model_pool(*backend)[*index].name,
                    ListEntry::Provider(_) => unreachable!(),
                };
                name_a.cmp(name_b)
            });
            return entries;
        }
        let desc = self.backend.descriptor();
        let pool = self.model_pool(self.backend);
        if desc.requires_qualified_model() {
            if let Some(ref provider) = self.provider {
                return pool
                    .iter()
                    .enumerate()
                    .filter(|(_, model)| desc.model_belongs_to_provider(&model.id, provider))
                    .map(|(index, _)| ListEntry::Model {
                        backend: self.backend,
                        index,
                    })
                    .collect();
            }
        }
        (0..pool.len())
            .map(|index| ListEntry::Model {
                backend: self.backend,
                index,
            })
            .collect()
    }

    fn matches_query(model: &ModelItem, query: &str) -> bool {
        crate::ui::modal::select::contains_ignore_ascii_case(&model.id, query)
            || crate::ui::modal::select::contains_ignore_ascii_case(&model.name, query)
    }

    pub(crate) fn selected_entry(&self) -> Option<ListEntry> {
        self.visible_entries().get(self.selected_model_idx).copied()
    }

    pub(crate) fn selected_model(&self) -> Option<&ModelItem> {
        match self.selected_entry()? {
            ListEntry::Model { backend, index } => Some(&self.model_pool(backend)[index]),
            ListEntry::Provider(_) => None,
        }
    }

    pub(crate) fn provider_label(&self, backend: BackendKind, model_id: &str) -> String {
        let id = backend
            .descriptor()
            .provider_id_for_model(model_id)
            .unwrap_or_default()
            .to_string();
        self.providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.name.clone())
            .unwrap_or_else(|| crate::ui::labels::provider_display_name(&id))
    }

    pub(crate) fn activate_provider(&mut self, index: usize) {
        let Some(provider) = self.providers.get(index).cloned() else {
            return;
        };
        self.backend = provider.backend;
        self.provider = Some(provider.id.clone());
        self.step = ModelEffortStep::SelectModel;
        self.query.clear();
        self.selected_model_idx = 0;
        self.scope_models_to_provider();
    }

    pub(crate) fn back_to_providers(&mut self) {
        self.step = ModelEffortStep::SelectProvider;
        self.query.clear();
        self.selected_model_idx = self
            .provider
            .as_deref()
            .and_then(|pid| self.providers.iter().position(|p| p.id == pid))
            .or_else(|| {
                self.providers
                    .iter()
                    .position(|provider| provider.backend == self.backend)
            })
            .unwrap_or(0);
    }

    pub(crate) fn scope_models_to_provider(&mut self) {
        self.selected_model_idx = 0;
        let idx = Self::default_effort_for_model(self.current_supported_efforts()).0;
        self.selected_effort_idx = idx;
    }

    pub(crate) fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn showing_providers(&self) -> bool {
        self.step == ModelEffortStep::SelectProvider && !self.searching()
    }

    pub fn set_backend_models(&mut self, target_backend: BackendKind, raw: Vec<(String, String)>) {
        let prev_provider_id = if self.showing_providers() {
            self.providers
                .get(self.selected_model_idx)
                .map(|p| p.id.clone())
        } else {
            None
        };
        let prev_model = self.selected_entry().and_then(|entry| match entry {
            ListEntry::Model { backend, index } => self
                .model_pool(backend)
                .get(index)
                .map(|m| (backend, m.id.clone())),
            ListEntry::Provider(_) => None,
        });
        let prev_effort = self
            .current_supported_efforts()
            .get(self.selected_effort_idx)
            .cloned();

        let items: Vec<ModelItem> = if !target_backend.descriptor().requires_qualified_model() {
            Self::normalize_catalog(raw)
        } else {
            let efforts: Vec<String> = target_backend
                .supported_efforts()
                .iter()
                .map(|effort| effort.to_string())
                .collect();
            raw.into_iter()
                .map(|(id, _name)| ModelItem {
                    name: crate::ui::labels::model_display_name(&id),
                    id,
                    supported_efforts: efforts.clone(),
                })
                .collect()
        };
        self.pools.insert(target_backend, items);
        self.rebuild_providers();

        let mut preserved_model = false;
        if self.showing_providers() {
            self.selected_model_idx = prev_provider_id
                .and_then(|pid| self.providers.iter().position(|p| p.id == pid))
                .unwrap_or_else(|| {
                    self.selected_model_idx
                        .min(self.providers.len().saturating_sub(1))
                });
        } else {
            let visible = self.visible_entries();
            let preserved_idx = prev_model.and_then(|(b, id)| {
                visible.iter().position(|entry| match entry {
                    ListEntry::Model { backend, index } => {
                        *backend == b
                            && self.model_pool(*backend).get(*index).map(|m| m.id.as_str())
                                == Some(id.as_str())
                    }
                    ListEntry::Provider(_) => false,
                })
            });
            preserved_model = preserved_idx.is_some();
            self.selected_model_idx = preserved_idx
                .unwrap_or_else(|| self.selected_model_idx.min(visible.len().saturating_sub(1)));
            if !preserved_model && visible.is_empty() && !self.searching() {
                self.query.clear();
                self.step = ModelEffortStep::SelectProvider;
            }
        }

        let efforts = self.current_supported_efforts();
        self.selected_effort_idx = if preserved_model {
            prev_effort
                .and_then(|eff| efforts.iter().position(|e| e == &eff))
                .unwrap_or_else(|| Self::default_effort_for_model(efforts).0)
        } else {
            Self::default_effort_for_model(efforts).0
        };
    }

    pub fn set_opencode_models(&mut self, raw: Vec<(String, String)>) {
        if let Some(qualified_backend) = BackendKind::ALL
            .iter()
            .copied()
            .find(|k| k.descriptor().requires_qualified_model())
        {
            self.set_backend_models(qualified_backend, raw);
        }
    }
}
