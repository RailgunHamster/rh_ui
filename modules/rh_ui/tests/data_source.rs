use rh_ui::{PersistentEntityId, UniversalUiRuntime, data::*};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

struct Meter([u8; 4]);
impl Values for Meter {
    fn get(&self, owner: PersistentEntityId, field: FieldKey) -> Option<Sample<'_>> {
        assert_eq!(owner, PersistentEntityId::from_name("Selected"));
        assert_eq!(field.component, key("Meter"));
        assert_eq!(field.field, key("Level"));
        Some(Sample {
            generation: 1,
            bytes: &self.0,
        })
    }
}

#[test]
fn updates_from_an_immutable_host_snapshot_without_a_game_world() {
    let mut ui = UniversalUiRuntime::new(320., 180.);
    let value = Arc::new(AtomicU32::new(25));
    let input = value.clone();
    let schema: Arc<[Schema]> = Arc::new([Schema {
        type_name: "Meter".to_string(),
        schema_version: 1,
        fields: vec![Field {
            name: "Level".to_string(),
            kind: FieldKind::F32,
        }],
    }]);
    ui.set_data_source(Some(Arc::new(move || {
        let level = input.load(Ordering::Relaxed);
        Arc::new(Snapshot {
            history: 1,
            revision: level as u64,
            schemas: schema.clone(),
            values: Arc::new(Meter((level as f32 / 100.).to_le_bytes())),
        })
    })));
    ui.hot_reload_rhss(".meter { width:100px; height:30px; background:#3567de; }");
    ui.hot_reload_rhui(
        r#"<Panel id="meter" class="meter" context="Data.Selected" :opacity="Meter.Level" />"#,
    )
    .unwrap();
    let before = ui.last_packet().sdf_instances[0].comp_ctrl[1];
    assert!(
        (before - 0.25).abs() < 0.01,
        "before={before}, {:?}",
        ui.binding_stats()
    );
    value.store(75, Ordering::Relaxed);
    let after = ui.build_frame(0.016).sdf_instances[0].comp_ctrl[1];
    assert!(
        (after - 0.75).abs() < 0.01,
        "after={after}, {:?}",
        ui.binding_stats()
    );
    assert_eq!(ui.binding_stats().revision, 75);
    assert_eq!(ui.binding_stats().failed, 0);
    assert!(
        ui.hot_reload_rhui(r#"<Panel context="Data.Selected" :opacity="Meter.Private" />"#)
            .is_err()
    );
}
