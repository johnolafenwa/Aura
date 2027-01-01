//! What `list` tells about a store.

use crate::calendar::time_or_dash;
use crate::state::State;

pub fn list(state: &State) -> Vec<String> {
    let registry = &state.registry;
    let mut lines = Vec::new();
    for entity in &registry.entities {
        lines.push(format!("entity {} {}", entity.name, entity.kind.name()));
    }
    for (source, stored) in registry.sources.iter().zip(&state.sources) {
        let watermark = (stored.watermark >= 0).then_some(stored.watermark);
        lines.push(format!(
            "source {} batches={} events={} late={} watermark={} closed={}",
            source.name,
            stored.batches.len(),
            stored.events(),
            stored.late(),
            time_or_dash(watermark),
            time_or_dash(watermark.map(|watermark| watermark - source.late))
        ));
    }
    for (view, stored) in registry.views.iter().zip(&state.views) {
        let online = stored.online.as_ref();
        lines.push(format!(
            "view {} boundary={} epoch={} files={} rows={} online={}",
            view.label(),
            time_or_dash(Some(stored.boundary)),
            stored.epoch,
            stored.files(),
            stored.rows(),
            online.map_or("-".to_string(), |online| online.file.rows.to_string())
        ));
    }
    for (service, served) in registry.services.iter().zip(&state.services) {
        lines.push(format!(
            "service {} outputs={} served={}",
            service.name,
            service.schema.len(),
            served.iter().map(|file| file.rows).sum::<usize>()
        ));
    }
    lines
}
