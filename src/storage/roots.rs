//! The saved selections and the paths in use are distinct. An offline drive
//! can never disappear from the manifest because the other root was edited.
use super::*;
use checked::{Identity, Stamp};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Anchor {
    directory: Identity,
    marker: Stamp,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct Roots {
    pub cache: Option<PathBuf>,
    pub models: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_anchor: Option<Anchor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    models_anchor: Option<Anchor>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl Roots {
    pub fn path(&self, models: bool) -> Option<&Path> {
        if models {
            self.models.as_deref()
        } else {
            self.cache.as_deref()
        }
    }
    fn anchor(&self, models: bool) -> Option<Anchor> {
        if models { self.models_anchor } else { self.cache_anchor }
    }
    pub fn select(&mut self, models: bool, path: PathBuf, anchor: Anchor) {
        if models {
            self.models = Some(path);
            self.models_anchor = Some(anchor);
        } else {
            self.cache = Some(path);
            self.cache_anchor = Some(anchor);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Manifest {
    file: Stamp,
    hash: [u8; 32],
}

#[derive(Clone)]
pub(super) struct State {
    pub profile: PathBuf,
    pub selected: Roots,
    pub error: Option<String>,
    profile_id: Option<Identity>,
    manifest: Option<Manifest>,
    // A legacy manifest can be read without rewriting it. Retain the
    // observed identity across retries even if that volume goes offline.
    observed: [Option<Anchor>; 2],
    online: [bool; 2],
}

static LIVE: LazyLock<RwLock<State>> = LazyLock::new(|| RwLock::new(State::initial(store::app_dir())));
pub(super) static MUTATION: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub(super) fn current() -> State {
    LIVE.read().unwrap_or_else(|e| e.into_inner()).clone()
}
pub(super) fn set(state: State) {
    *LIVE.write().unwrap_or_else(|e| e.into_inner()) = state;
}
pub(crate) fn init() {
    let state = State::load(store::app_dir(), None);
    if state.error.is_some() || state.offline(false) || state.offline(true) {
        crate::diagnostics::record(format_args!("Хранилище | выбранная папка недоступна, путь сохранён"));
    }
    set(state);
}
pub(crate) fn cache() -> PathBuf {
    LIVE.read().unwrap_or_else(|e| e.into_inner()).root(false)
}
pub(crate) fn models() -> PathBuf {
    LIVE.read().unwrap_or_else(|e| e.into_inner()).root(true)
}
pub(crate) fn transcripts() -> PathBuf {
    LIVE.read().unwrap_or_else(|e| e.into_inner()).transcripts()
}
pub(crate) fn for_tools(dir: &Path) -> PathBuf {
    if dir == store::tools_dir() {
        models()
    } else {
        dir.with_file_name("models")
    }
}

fn read_manifest(profile: &Path) -> R<(Roots, Option<Manifest>)> {
    let path = profile.join("resource-folders.json");
    if checked::absent(&path) {
        return Ok((Roots::default(), None));
    }
    let (bytes, file) = checked::bytes(&path, 1024 * 1024)?;
    let saved: Roots = serde_json::from_slice(&bytes)
        .map_err(|_| crate::t("Не удалось прочитать список папок. Исходный файл сохранён."))?;
    if [saved.cache.as_deref(), saved.models.as_deref()]
        .into_iter()
        .flatten()
        .any(|p| !checked::local(p))
    {
        return Err(crate::t("В списке папок есть небезопасный путь. Проверь файл resource-folders.json.").into());
    }
    Ok((
        saved,
        Some(Manifest {
            file,
            hash: Sha256::digest(bytes).into(),
        }),
    ))
}

pub(super) fn marker(profile: &Path) -> String {
    format!("{:x}", Sha256::digest(profile.to_string_lossy().as_bytes()))
}
pub(super) fn anchor(path: &Path, profile: &Path) -> R<Anchor> {
    let directory = checked::directory(path).map_err(|e| store::disk_hint(&e))?;
    let (content, stamp) = checked::bytes(&path.join(".fc-data"), 128)?;
    if content != marker(profile).as_bytes() {
        return Err(crate::t("Папка не принадлежит этому профилю.").into());
    }
    Ok(Anchor {
        directory,
        marker: stamp,
    })
}

impl State {
    fn initial(profile: PathBuf) -> Self {
        Self {
            profile,
            selected: Roots::default(),
            error: None,
            profile_id: None,
            manifest: None,
            observed: [None; 2],
            online: [false; 2],
        }
    }
    pub fn load(profile: PathBuf, previous: Option<&Self>) -> Self {
        let mut state = Self::initial(profile.clone());
        let load = || -> R<(Identity, Roots, Option<Manifest>)> {
            let id = checked::directory(&profile).map_err(|e| store::disk_hint(&e))?;
            if previous.and_then(|s| s.profile_id).is_some_and(|old| old != id) {
                return Err(crate::t("Диск профиля изменился. Верни исходный диск.").into());
            }
            let (selected, saved) = read_manifest(&profile)?;
            if let Some(old) = previous
                && old.error.is_none()
                && old.manifest != saved
            {
                return Err(
                    crate::t("Список папок изменился вне приложения. Проверь профиль и перезапусти FastClipper.").into(),
                );
            }
            Ok((id, selected, saved))
        };
        let (id, roots, saved) = match load() {
            Ok(v) => v,
            Err(error) => {
                if let Some(old) = previous {
                    state = old.clone();
                }
                state.error = Some(error);
                return state;
            }
        };
        state.profile_id = Some(id);
        state.selected = roots;
        state.manifest = saved;
        for model in [false, true] {
            let i = usize::from(model);
            let Some(path) = state.selected.path(model) else {
                continue;
            };
            let old = previous
                .filter(|s| s.selected.path(model) == Some(path))
                .and_then(|s| s.observed[i]);
            let expected = state.selected.anchor(model).or(old);
            state.observed[i] = expected;
            if let Ok(actual) = anchor(path, &profile)
                && expected.is_none_or(|a| a == actual)
            {
                state.observed[i] = Some(actual);
                state.online[i] = true;
            }
        }
        if state.overlaps() {
            state.online = [false; 2];
            state.error = Some(crate::t("Папки кэша, расшифровок и моделей пересекаются. Проверь их расположение.").into());
        }
        state
    }

    pub fn offline(&self, model: bool) -> bool {
        self.selected.path(model).is_some() && !self.online[usize::from(model)]
    }

    pub fn root(&self, model: bool) -> PathBuf {
        if self.online[usize::from(model)]
            && let Some(path) = self.selected.path(model)
        {
            return path.into();
        }
        self.profile.join(if model { "models" } else { "cache" })
    }

    pub fn transcripts(&self) -> PathBuf {
        if self.online[0] {
            self.root(false).join("transcripts")
        } else {
            self.profile.join("transcripts")
        }
    }

    pub fn reserved(&self) -> Vec<PathBuf> {
        let mut dirs = vec![
            self.profile.clone(),
            self.root(false),
            self.root(true),
            self.transcripts(),
            self.profile.join("transcripts"),
            self.profile.join("tools"),
            store::tmp_dir(),
        ];
        dirs.extend(self.selected.cache.iter().cloned());
        dirs.extend(self.selected.models.iter().cloned());
        dirs
    }

    fn overlaps(&self) -> bool {
        let app = store::path_key(&self.profile);
        let tmp = store::path_key(&store::tmp_dir());
        let roots = self
            .selected
            .cache
            .iter()
            .chain(self.selected.models.iter())
            .map(|p| store::path_key(p))
            .collect::<Vec<_>>();
        let overlap = |a: &Path, b: &Path| a.starts_with(b) || b.starts_with(a);
        roots.iter().any(|p| overlap(p, &app) || overlap(p, &tmp))
            || (roots.len() == 2 && overlap(&roots[0], &roots[1]))
    }

    pub fn check_manifest(&self) -> R<()> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let id = self.profile_id.ok_or(crate::t("Профиль не загружен."))?;
        let _profile = checked::locked_directory(&self.profile, id)?;
        let (roots, manifest) = read_manifest(&self.profile)?;
        if manifest != self.manifest || roots != self.selected {
            return Err(crate::t("Список папок изменился. Проверь подключение диска и перезапусти приложение.").into());
        }
        Ok(())
    }

    pub fn check_root(&self, model: bool) -> R<()> {
        if self.offline(model) {
            return Err(crate::t("Выбранная папка отключена. Подключи диск и нажми «Проверить диски».").into());
        }
        let root = self.root(model);
        if self.selected.path(model).is_some() {
            if anchor(&root, &self.profile).ok() != self.observed[usize::from(model)] {
                return Err(crate::t("Папка или диск изменились. Подключи исходный диск и нажми «Проверить диски».").into());
            }
        } else if !checked::absent(&root) && checked::directory(&root).is_err() {
            return Err(crate::t("Папка профиля недоступна или содержит ссылку.").into());
        }
        Ok(())
    }

    pub fn ready(&self, model: bool) -> R<()> {
        self.check_manifest()?;
        self.check_root(model)
    }

    pub fn save(&mut self, model: bool, path: PathBuf, seal: Anchor) -> R<()> {
        self.ready(model)?;
        if anchor(&path, &self.profile)? != seal {
            return Err(crate::t("Папка назначения изменилась.").into());
        }
        let mut updated = self.selected.clone();
        updated.select(model, path, seal);
        store::write_json(&self.profile.join("resource-folders.json"), &updated)
            .map_err(|e| store::disk_hint(&e))?;
        let (saved, version) = read_manifest(&self.profile)?;
        if saved != updated {
            return Err(crate::t("Не удалось подтвердить сохранение папок.").into());
        }
        self.manifest = version;
        self.selected = updated;
        self.online[usize::from(model)] = true;
        self.observed[usize::from(model)] = Some(seal);
        Ok(())
    }
}
