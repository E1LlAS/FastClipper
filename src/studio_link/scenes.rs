//! A snapshot for the main canvas. Groups and nested scenes are rendered in
//! their parents' coordinates, including parent crop, transform and visibility.
use super::geometry::Frame;
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Debug)]
pub(super) struct Source {
    pub name: String,
    pub rect: Option<[f64; 4]>,
    pub enabled: bool,
}
pub(super) type List = Arc<Vec<(String, Vec<Source>)>>;
struct Layer {
    id: Option<i64>,
    name: String,
    enabled: bool,
    frame: Option<Frame>,
    nested: bool,
}
#[derive(Default)]
pub(super) struct Catalogue {
    pub canvas: [f64; 2],
    pub scenes: Vec<String>,
    layers: HashMap<String, Vec<Layer>>,
}
impl Catalogue {
    pub(super) fn new(canvas: [f64; 2], scenes: Vec<String>) -> Self {
        Self {
            canvas,
            scenes,
            layers: HashMap::new(),
        }
    }
    pub(super) fn contains(&self, scene: &str) -> bool {
        self.layers.contains_key(scene)
    }
    pub(super) fn insert(&mut self, scene: String, rows: &[Value]) -> Vec<String> {
        let mut groups = Vec::new();
        let layers = rows
            .iter()
            .take(256)
            .filter_map(|row| {
                let name = row["sourceName"]
                    .as_str()
                    .filter(|n| !n.is_empty() && n.len() <= 1024)?
                    .to_owned();
                let group = row["isGroup"] == true;
                if group {
                    groups.push(name.clone())
                }
                Some(Layer {
                    id: row["sceneItemId"].as_i64(),
                    name,
                    enabled: row["sceneItemEnabled"] == true,
                    frame: Frame::read(&row["sceneItemTransform"]),
                    nested: group || row["sourceType"] == "OBS_SOURCE_TYPE_SCENE",
                })
            })
            .collect();
        self.layers.insert(scene, layers);
        groups
    }
    pub(super) fn update(&mut self, event: &Value) -> Option<()> {
        let scene = event["sceneName"].as_str()?;
        let id = event["sceneItemId"].as_i64()?;
        let item = self
            .layers
            .get_mut(scene)?
            .iter_mut()
            .find(|row| row.id == Some(id))?;
        if let Some(enabled) = event["sceneItemEnabled"].as_bool() {
            item.enabled = enabled
        } else if event["sceneItemTransform"].is_object() {
            item.frame = Frame::read(&event["sceneItemTransform"])
        } else {
            return None;
        }
        Some(())
    }
    fn collect<'a>(
        &'a self,
        scene: &'a str,
        enabled: bool,
        parents: &mut Vec<&'a Frame>,
        out: &mut Vec<Source>,
    ) {
        let Some(items) = self.layers.get(scene) else {
            return;
        };
        for item in items {
            if out.len() >= 512 {
                break;
            }
            let enabled = enabled && item.enabled;
            let rect = item
                .frame
                .as_ref()
                .and_then(|frame| frame.rect(self.canvas[0], self.canvas[1], parents));
            out.push(Source {
                name: item.name.clone(),
                rect,
                enabled,
            });
            if item.nested
                && parents.len() < 8
                && let Some(frame) = &item.frame
            {
                parents.push(frame);
                self.collect(&item.name, enabled, parents, out);
                parents.pop();
            }
        }
    }
    fn sources(&self, scene: &str) -> Vec<Source> {
        let mut out = Vec::new();
        self.collect(scene, true, &mut Vec::new(), &mut out);
        out
    }
    pub(super) fn list(&self) -> List {
        Arc::new(
            self.scenes
                .iter()
                .map(|name| (name.clone(), self.sources(name)))
                .collect(),
        )
    }
    pub(super) fn camera(&self, scene: &str, name: &str) -> Option<[f64; 4]> {
        if name.is_empty() {
            return None;
        }
        // OBS enumerates bottom to top. If a camera is reused, prefer its
        // uppermost visible occurrence rather than a hidden duplicate.
        self.sources(scene)
            .into_iter()
            .rev()
            .filter(|s| s.enabled && s.name == name)
            .find_map(|s| s.rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn nested_source_follows_group_visibility_and_child_transform() {
        let mut c = Catalogue::new([1000., 500.], vec!["A".into(), "B".into()]);
        let layer = |name: &str, group: bool, x: i32, y: i32| {
            json!({"sceneItemId":1,"sourceName":name,
            "sceneItemEnabled":true,"isGroup":group,"sourceType":"OBS_SOURCE_TYPE_SCENE",
            "sceneItemTransform":{"positionX":x,"positionY":y,"width":400,"height":200}})
        };
        c.insert("A".into(), &[layer("B", false, 600, 300)]);
        assert_eq!(
            c.insert("B".into(), &[layer("group", true, 200, 100)]),
            ["group"]
        );
        c.insert(
            "group".into(),
            &[
                json!({"sceneItemId":1,"sourceName":"cam","sceneItemEnabled":true,
            "sceneItemTransform":{"positionX":0,"positionY":0,"width":300,"height":200}}),
            ],
        );
        assert_eq!(c.camera("A", "cam"), Some([0.8, 0.8, 1., 1.]));
        assert_eq!(c.camera("B", "cam"), Some([0.2, 0.2, 0.5, 0.6]));
        c.update(
            &json!({"sceneName":"group","sceneItemId":1,"sceneItemTransform":{
            "positionX":0,"positionY":0,"width":100,"height":50}}),
        )
        .unwrap();
        assert_eq!(c.camera("A", "cam"), Some([0.8, 0.8, 0.9, 0.9]));
        c.update(&json!({"sceneName":"B","sceneItemId":1,"sceneItemEnabled":false}))
            .unwrap();
        assert!(c.camera("A", "cam").is_none());
        assert!(!c.list()[0].1.last().unwrap().enabled);
    }
}
