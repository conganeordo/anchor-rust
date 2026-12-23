use anchor_runtime::{render_draws, Project};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{Rgba, RgbaImage};
use serde_json::{json, Value};

fn solid(c: [u8; 4]) -> String {
    let img = RgbaImage::from_pixel(2, 2, Rgba(c));
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
    STANDARD.encode(buf.into_inner())
}
fn fixture() -> Value {
    let rest = json!({"p":[{"x":0,"y":0},{"x":0,"y":10},{"x":0,"y":20}],"v":[0]});
    json!({"anchor":2,"mode":0,"current":"walk",
    "clips":[{"title":"walk","length":12,"fps":24,"frames":[],"events":[{"name":"step","t":8}],"rest":rest},
             {"title":"rest","length":4,"fps":12,"frames":[],"events":[],"rest":rest}],
    "points":[{"p":{"x":0,"y":0},"fixed":true},{"p":{"x":0,"y":10},"fixed":false},
    {"p":{"x":0,"y":20},"fixed":false,"tracks":{"walk":{"p":[{"t":0,"value":{"x":0,"y":20},"curve":"linear"},{"t":8,"value":{"x":18,"y":0},"curve":"linear"}]}}}],
    "layers":[{"title":"Ribbon","origin":{"x":-5,"y":0},"size":{"x":10,"y":20},
        "ids":[0,1,2],"local":[{"x":5,"y":0},{"x":5,"y":10},{"x":5,"y":20}],
        "soft":true,"visible":true,"variant":0,"assets":[solid([255,0,0,255]),solid([0,255,0,255])],"skins":{"night":1},
        "tracks":{"walk":{"opacity":[{"t":0,"value":0,"curve":[0.25,0,0.75,1]},{"t":8,"value":1,"curve":"linear"}],
        "variant":[{"t":0,"value":0,"curve":"step"},{"t":8,"value":1,"curve":"step"}]}}
    }]})
}
fn open(value: &Value) -> Result<Project, String> {
    Project::load(&serde_json::to_vec(value).unwrap())
}
#[test]
fn sampling_is_random_access() {
    let mut r = open(&fixture()).unwrap();
    assert_eq!(r.clips().collect::<Vec<_>>(), ["walk", "rest"]);
    assert_eq!(r.events()[0].name, "step");
    assert!((r.anchors(4.5)[2][0] - 10.125).abs() < 0.0001);
    assert_eq!(r.anchors(4.5), r.anchors(-7.5));
    assert_eq!(r.anchors(f32::NAN), r.anchors(0.));
    assert_eq!(r.anchors(12.), r.anchors(0.));
    assert_eq!(r.sample(7.999, None)[0].texture.get_pixel(0, 0)[0], 255);
    assert_eq!(r.sample(8., None)[0].texture.get_pixel(0, 0)[1], 255);
    assert_eq!(
        r.sample(1., Some("night"))[0].texture.get_pixel(0, 0)[1],
        255
    );
    assert!((r.sample(4., None)[0].opacity - 0.5).abs() < 0.00001);
    assert!(r.select_clip("no such clip").is_err());
    assert_eq!(r.name(), "walk");
    r.select_clip("rest").unwrap();
    assert_eq!(r.anchors(2.)[2], [0., 20.]);
    assert_eq!(r.sample(3., None)[0].opacity, 1.);
    assert_eq!(r.sample(3., None)[0].texture.get_pixel(0, 0)[0], 255);
    let img = render_draws(r.sample(0., None), 16, 80, 1., [0., 0.]).unwrap();
    assert_eq!(img.get_pixel(8, 58)[3], 255);
    assert_eq!(img.get_pixel(8, 65)[3], 0);
}
#[test]
fn unreachable_target() {
    let mut doc = fixture();
    doc["points"][2]["tracks"]["walk"]["p"][1]["value"]["x"] = json!(30);
    for (i, (root, tip)) in [(0., 20.), (10., 30.), (0., 30.)].into_iter().enumerate() {
        doc["mode"] = json!(i);
        let positions = open(&doc).unwrap().anchors(8.);
        assert!((positions[0][0] - root).abs() < 0.0001);
        assert!((positions[2][0] - tip).abs() < 0.0001);
    }
}
#[test]
fn malformed_projects_are_rejected() {
    for (path, value) in [
        ("/anchor", json!(3)),
        ("/mode", json!(4)),
        ("/current", json!("absent")),
        ("/clips/0/rest/v/0", json!(2)),
        ("/clips/1/length", json!(0)),
        ("/clips/0/events/0/t", json!(15)),
        ("/clips/1/title", json!("walk")),
        ("/layers/0/ids/1", json!(8)),
        ("/layers/0/assets/0", json!("not a png")),
        ("/layers/0/skins/night", json!(4)),
        ("/layers/0/tracks/walk/variant/0/curve", json!("linear")),
        ("/points/2/tracks/walk/p/0/curve", json!([0.0, 0.5, 1.0])),
        ("/points/2/tracks/walk/p/0/t", json!(9)),
    ] {
        let mut doc = fixture();
        *doc.pointer_mut(path).unwrap() = value;
        assert!(open(&doc).is_err(), "accepted {path}");
    }
    let mut doc = fixture();
    doc["layers"][0]["effects"] =
        json!([{"id":"custom","enabled":true,"amount":1,"cycles":1,"damping":1,"x":0,"y":0}]);
    assert!(open(&doc).err().unwrap().contains("bake"));
}
#[test]
fn transport_crosses_wraps_and_stops_exactly_once() {
    use anchor_runtime::{Playback, Tick};
    let mut doc = fixture();
    doc["clips"][0]["events"] =
        json!([{"t":8,"name":"step"},{"t":0,"name":"start"},{"t":12,"name":"finish"}]);
    let r = open(&doc).unwrap();
    let mut a = Playback::new(&r);
    let mut b = Playback::new(&r);
    assert_eq!(a.play(true).events, ["start"]);
    assert_eq!(
        a.tick(1.0).unwrap().events,
        ["step", "finish", "start", "step", "finish", "start"]
    );
    a.seek(9.);
    a.speed = -1.;
    assert_eq!(a.tick(0.5).unwrap().events, ["step", "start", "finish"]);
    assert_eq!(a.position(), 9.);
    assert_eq!(b.position(), 0.);
    a.pause();
    assert_eq!(a.tick(1.).unwrap(), Tick::default());
    assert!(a.play(false).events.is_empty());
    assert!(a.tick(f64::INFINITY).is_err());
    assert!(a.tick(1e12).is_err());
    assert_eq!(a.position(), 9.);
    b.looping = false;
    b.play(true);
    assert_eq!(
        b.tick(2.).unwrap(),
        Tick {
            events: vec!["step", "finish"],
            finished: true
        }
    );
    assert!(!b.playing());
    assert_eq!(b.tick(1.).unwrap(), Tick::default());
    assert_eq!(b.position(), 12.);
    assert_eq!(b.sample(None)[0].opacity, 1.);
    b.stop();
    assert_eq!(b.sample(None)[0].opacity, 0.);
}
#[test]
fn directional_pins() {
    let mut doc = fixture();
    doc["points"][0]["fixed"] = json!(false);
    doc["points"][0]["block"] = json!(true);
    doc["points"][1]["parent"] = json!(0);
    doc["points"][2]["parent"] = json!(1);
    doc["mode"] = json!(1);
    doc["points"][2]["tracks"]["walk"]["p"][1]["value"]["x"] = json!(30);
    assert_eq!(open(&doc).unwrap().anchors(8.)[0], [0., 0.]);
    let track = doc["points"][2]["tracks"].take();
    doc["points"][2].as_object_mut().unwrap().remove("tracks");
    doc["points"][0]["tracks"] = track;
    assert_eq!(open(&doc).unwrap().anchors(8.)[2], [30., 20.]);
    doc["points"][0]["locked"] = json!(true);
    doc["points"][0]["p"]["x"] = json!(13);
    assert_eq!(open(&doc).unwrap().anchors(8.)[0], [13., 0.]);
    doc["points"][0]["parent"] = json!(2);
    assert!(open(&doc).is_err());
}

#[test]
fn mixer_blends_layers_and_interrupts_without_reset() {
    let mut doc = fixture();
    let layer = &mut doc["layers"][0];
    layer["ids"] = json!([0]);
    layer["local"] = json!([{"x":5,"y":10}]);
    layer["soft"] = json!(false);
    layer["tracks"] = json!({
        "walk":{"turn":[{"t":0,"value":350,"curve":"linear"}]},
        "rest":{"turn":[{"t":0,"value":10,"curve":"linear"}],
                "opacity":[{"t":0,"value":0,"curve":"linear"}],
                "variant":[{"t":0,"value":1,"curve":"step"}],
                "magnify":[{"t":0,"value":2,"curve":"linear"}]}
    });
    let mut m = anchor_runtime::Mixer::new(open(&doc).unwrap());
    m.play_clip("walk", 0.).unwrap();
    m.play_clip("rest", 1.).unwrap();
    m.tick(0.25).unwrap();
    assert_eq!(m.sample(None)[0].texture.get_pixel(0, 0)[0], 255);
    m.pause();
    m.tick(1.).unwrap();
    assert_eq!(m.sample(None)[0].opacity, 0.75);
    m.resume();
    m.tick(0.25).unwrap();
    let mid = m.sample(None);
    assert_eq!(mid[0].opacity, 0.5);
    assert_eq!(mid[0].texture.get_pixel(0, 0)[1], 255);
    let v = mid[0].vertices[0];
    assert!((v[0] + 7.5).abs() < 0.001 && (v[1] + 15.).abs() < 0.001);
    assert!(m.play_clip("bad", 1.).is_err());
    m.play_clip("walk", 0.3).unwrap();
    assert_eq!(v, m.sample(None)[0].vertices[0]);
    m.looping = false;
    m.play_clip("rest", 10.).unwrap();
    assert!(m.tick(0.5).unwrap().finished);
    assert_eq!(m.sample(None)[0].opacity, 0.);
}

#[test]
fn control_and_draw_order() {
    let mut f = fixture();
    f["points"][1]["title"] = json!("hand");
    f["points"][2]["title"] = json!("tip");
    let mut layer = f["layers"][0].clone();
    layer["title"] = json!("sign");
    f["layers"].as_array_mut().unwrap().push(layer);
    for c in f["clips"].as_array_mut().unwrap() {
        c["rest"]["v"] = json!([0, 0]);
        for k in c["frames"].as_array_mut().unwrap() {
            k["pose"]["v"] = json!([0, 0]);
        }
    }
    f["clips"][0]["order"] = json!([{"t":2,"value":[1,0]}]);
    let mut mixer = anchor_runtime::Mixer::new(open(&f).unwrap());
    assert_eq!(mixer.sample(None)[0].name, "Ribbon");
    let marker = mixer.marker("hand", Some("tip"), [2., 0.]).unwrap();
    assert!((marker[1] - 12.).abs() < 0.001);
    mixer.set_target("hand", [8., 10.], 0.5).unwrap();
    let half = mixer.anchors()[1];
    // The interpolated target lies beyond the fixed segment's reach.
    assert!(half[0] > 0. && (half[0].hypot(half[1]) - 10.).abs() < 0.001);
    mixer.set_target("hand", [4., 10.], 1.).unwrap();
    assert_eq!(mixer.anchors()[1], half);
    mixer.release_target("hand").unwrap();
    assert_eq!(mixer.anchors()[1], [0., 10.]);
    mixer.seek(2.);
    mixer
        .set_texture("sign", Some(RgbaImage::new(5, 6)))
        .unwrap();
    assert_eq!(mixer.sample(None)[0].name, "sign");
    assert_eq!(mixer.sample(None)[0].texture.width(), 5);
    mixer.set_texture("sign", None).unwrap();
    assert_eq!(mixer.sample(None)[0].texture.width(), 2);
    assert!(mixer.set_texture("absent", None).is_err());
    f["clips"][0]["order"][0]["value"] = json!([1, 1]);
    assert!(open(&f).is_err());
}

#[test]
fn synchronized_switch_keeps_cycle_and_is_silent() {
    let mut f = fixture();
    f["clips"][1]["events"] = json!([{"t":0,"name":"entry"}]);
    let mut m = anchor_runtime::Mixer::new(open(&f).unwrap());
    m.seek(9.);
    assert!(m.play_synced("rest", 0.12).unwrap().events.is_empty());
    assert_eq!(m.position(), 3.);
    assert_eq!(m.normalized_phase(), 0.75);
    assert!(m.play_synced("missing", 0.).is_err());
    assert_eq!(m.position(), 3.);
    assert_eq!(m.play_clip("rest", 0.).unwrap().events, ["entry"]);
}

#[test]
fn host_owned_textures_preserve_pose_mesh_and_slot_indices() {
    let mut doc = fixture();
    let portable = Project::load(&serde_json::to_vec(&doc).unwrap()).unwrap();
    doc["layers"][0]["assets"] = json!(["", ""]);
    let bytes = serde_json::to_vec(&doc).unwrap();
    assert!(Project::load(&bytes).is_err());
    let mut host = anchor_runtime::EngineRig::load(&bytes).unwrap();
    for t in [0., 4., 8.] {
        let pose = host.sample("walk", t, 1., false, false).unwrap();
        let expected = portable.sample(t as f32, None);
        assert_eq!(&pose[..3], portable.anchors(t as f32));
        assert_eq!(pose[4][0], expected[0].opacity);
        assert_eq!(pose[4][1], if t == 8. { 1. } else { 0. });
        let verts = host
            .mesh(0, t as f32, &pose[..3], pose[3], |_, _| unreachable!())
            .unwrap();
        assert_eq!(verts, expected[0].vertices);
    }
    assert!(host.solve(0., &[], &[], "targets").is_err());
    assert!(host.sample("walk", f64::NAN, 1., false, false).is_err());
}

#[test]
fn attachment_inheritance_controls_and_cycles() {
    let mut doc = fixture();
    doc["mode"] = json!(2);
    doc["points"][2] = json!({"fixed":false,"parent":0,"p":{"x":5,"y":0},
        "attachment":{"origin":{"x":0,"y":0},"axis":{"x":5,"y":0},"offset":{"x":5,"y":0},
        "direction":1,"translation":1,"rotation":1,"scale":1,"angle":0,"min_angle":-360,"max_angle":360}});
    let p = open(&doc).unwrap();
    assert!(p.anchors(0.)[2][0].abs() < 0.001);
    assert_eq!(p.anchors(0.)[2][1], 10.);
    doc["points"][2]["tracks"] = json!({"walk":{"control":[
        {"t":0,"value":{"follow":true,"locked":true,"block":false,"world":{"x":7,"y":9}},"curve":"step"},
        {"t":2,"value":{"follow":false,"locked":false,"block":false,"world":{"x":7,"y":9}},"curve":"step"},
        {"t":4,"value":{"follow":true,"locked":false,"block":true,"world":{"x":7,"y":9}},"curve":"step"}
    ]}});
    let p = open(&doc).unwrap();
    assert_eq!(p.anchors(1.)[2], [7., 9.]);
    assert_eq!(p.anchors(3.)[2], [0., 20.]);
    assert_eq!(p.anchors(5.)[2][1], 10.);
    doc["points"][1]["parent"] = json!(2);
    assert!(open(&doc).is_err());
    doc["points"][1].as_object_mut().unwrap().remove("parent");
    doc["points"][2]["attachment"]["scale"] = json!(2);
    assert!(open(&doc).is_err());
}

#[test]
fn stitched_materials_cover_gaps_in_rust_and_host() {
    let mut doc = fixture();
    doc["mode"] = json!(2);
    let mut l = doc["layers"][0].clone();
    l["coords"] = json!([{"x":0,"y":0},{"x":1,"y":0},{"x":1,"y":1},{"x":0,"y":1}]);
    l["tris"] = json!([0, 1, 2, 0, 2, 3]);
    l["weights"] = json!([1, 1, 1, 1]);
    let mut b = l.clone();
    b["ids"] = json!([]);
    b["local"] = json!([]);
    b["origin"] = json!({"x":-5,"y":27});
    l["material"] =
        json!({"area":[0,0,1,1],"stiffness":[0,0,1,1],"bend":[0,0,1,1],"stretch":[0,0,1,1]});
    l["seams"] = json!([{"other":1,"edge":[3,2],"paired":[0,1],"width":0.9,"limit":1.1,"radius":5,"overlap":0}]);
    doc["layers"] = json!([l, b]);
    for clip in doc["clips"].as_array_mut().unwrap() {
        clip["rest"]["v"] = json!([0, 0]);
    }
    let project = open(&doc).unwrap();
    let mut host = anchor_runtime::EngineRig::load(&serde_json::to_vec(&doc).unwrap()).unwrap();
    for t in [0., 1.5, 5., 9.] {
        let draws = project.sample(t, None);
        assert_eq!(draws[0].vertices[2], draws[1].vertices[1]);
        assert_eq!(draws[0].vertices[3], draws[1].vertices[0]);
        let pose = host.sample("walk", t as f64, 1., false, false).unwrap();
        let mut flat = vec![];
        for i in 0..2 {
            flat.extend(host.mesh(i, t, &pose[..3], [0., 1.], |_, _| {}).unwrap());
        }
        let actual = host.stitch(flat).unwrap();
        assert_eq!(actual[..4], draws[0].vertices);
        assert_eq!(actual[4..], draws[1].vertices);
    }
    doc["layers"][0]["seams"][0]["other"] = json!(0);
    assert!(open(&doc).is_err());
    doc["layers"][0]["seams"][0]["other"] = json!(1);
    doc["layers"][0]["material"]["area"] = json!([0, 1]);
    assert!(open(&doc).is_err());
}

#[test]
fn support_intervals_hold_position_angle_and_release() {
    let mut d = fixture();
    d["mode"] = json!(2);
    let c = json!({"pins":[1,2],"targets":[{"x":0,"y":10},{"x":0,"y":20}],
        "start":0,"end":8,"ease_in":2,"ease_out":2,"weight":1,"tolerance":0.1,
        "displacement":{"x":8,"y":0}});
    let free = open(&d).unwrap();
    d["clips"][0]["contacts"] = json!([c]);
    let p = open(&d).unwrap();
    assert_eq!(p.anchors(4.)[1], [-4., 10.]);
    assert_eq!(p.anchors(4.)[2], [-4., 20.]);
    // The unconstrained pose already includes IK from the animated tip.
    for t in [1., 7.] {
        let natural = free.anchors(t)[1];
        let got = p.anchors(t)[1];
        assert!((got[0] - (natural[0] - t) * 0.5).abs() < 0.0001);
        assert!((got[1] - (natural[1] + 10.) * 0.5).abs() < 0.0001);
    }
    assert_eq!(p.anchors(8.), free.anchors(8.));
    assert_eq!(p.anchors(9.), free.anchors(9.));
    d["clips"][0]["contacts"] = json!([c, c]);
    assert!(open(&d).is_err());
    d["clips"][0]["contacts"] = json!([c]);
    d["clips"][0]["contacts"][0]["pins"] = json!([1, 99]);
    assert!(open(&d).is_err());
}

#[test]
fn common_support_cancels_world_motion_during_a_fade() {
    let mut doc = fixture();
    doc["mode"] = json!(2);
    let c = json!({"pins":[1],"targets":[{"x":0,"y":10}],"start":0,"end":4,
        "ease_in":0,"ease_out":0,"weight":1,"tolerance":0.01,"displacement":{"x":4,"y":0}});
    doc["clips"][0]["contacts"] = json!([c]);
    doc["clips"][1]["contacts"] = json!([c]);
    doc["clips"][1]["contacts"][0]["displacement"]["x"] = json!(8);
    let mut mixer = anchor_runtime::Mixer::new(open(&doc).unwrap());
    mixer.seek(2.);
    mixer.play_contact_synced("rest", 0.25).unwrap();
    assert!((mixer.position() - 1.).abs() < 1e-6);
    for step in 1..=4 {
        mixer.tick(1. / 48.).unwrap();
        assert!((mixer.anchors()[1][0] + 2. + 0.5 * step as f32).abs() < 1e-5);
    }
}

#[test]
fn interrupted_fades_emit_only_current_clip_events_in_order() {
    let mut doc = fixture();
    doc["clips"][1]["events"] = json!([
        {"t":0,"name":"enter"},
        {"t":1,"name":"first"},
        {"t":1,"name":"second"}
    ]);
    let mut mixer = anchor_runtime::Mixer::new(open(&doc).unwrap());
    mixer.play_clip("walk", 0.).unwrap();
    mixer.tick(0.25).unwrap();
    assert_eq!(mixer.play_clip("rest", 1.).unwrap().events, ["enter"]);
    assert_eq!(mixer.tick(0.125).unwrap().events, ["first", "second"]);
    assert!(mixer.play_clip("walk", 0.5).unwrap().events.is_empty());
    assert_eq!(mixer.tick(0.375).unwrap().events, ["step"]);
    assert!(mixer.play_synced("rest", 0.3).unwrap().events.is_empty());
}

#[test]
fn in_place_corrects_mesh_and_markers_after_solving() {
    let mut doc = fixture();
    doc["points"][2]["title"] = json!("tip");
    let raw = open(&doc).unwrap();
    doc["clips"][0]["in_place"] = json!({"pin":2, "x":false, "y":true});
    let corrected = open(&doc).unwrap();
    for t in [0., 2.5, 8., 11., 12., -3.] {
        let before = raw.anchors(t);
        let after = corrected.anchors(t);
        let dy = 20. - before[2][1];
        assert!((after[2][1] - 20.).abs() < 0.0001);
        assert!((after[2][0] - before[2][0]).abs() < 0.0001);
        assert!((corrected.marker(t, "tip").unwrap()[1] - after[2][1]).abs() < 0.0001);
        for (a, b) in raw.sample(t, None)[0]
            .vertices
            .iter()
            .zip(&corrected.sample(t, None)[0].vertices)
        {
            assert!((a[0] - b[0]).abs() < 0.0001);
            assert!((a[1] + dy - b[1]).abs() < 0.0001);
        }
    }
    let mut mixer = anchor_runtime::Mixer::new(corrected);
    mixer.seek(8.);
    let initial = mixer.marker("tip", None, [0.; 2]).unwrap();
    mixer.play_clip("rest", 0.5).unwrap();
    assert_eq!(mixer.marker("tip", None, [0.; 2]).unwrap(), initial);
    mixer.tick(0.25).unwrap();
    let midpoint = mixer.marker("tip", None, [0.; 2]).unwrap();
    mixer.play_clip("walk", 0.25).unwrap();
    assert_eq!(mixer.marker("tip", None, [0.; 2]).unwrap(), midpoint);
    mixer.tick(0.25).unwrap();
    assert!((mixer.marker("tip", None, [0.; 2]).unwrap()[1] - 20.).abs() < 0.0001);
    doc["clips"][0]["in_place"] = json!({"pin":99, "x":true, "y":true});
    assert!(open(&doc).is_err());
    doc["clips"][0]["in_place"] = json!({"pin":0, "x":false, "y":false});
    assert!(open(&doc).is_err());
}
