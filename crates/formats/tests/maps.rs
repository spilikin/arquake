use formats::Bsp;
use formats::entities;
use pmove::Contents;

/// A map split by the plane z = 0: air above, solid below, with one lit 32x32
/// floor face.
fn small_map(wide: bool) -> Vec<u8> {
    fn ints(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    let short = |values: &[i32]| -> Vec<u8> {
        if wide {
            ints(values)
        } else {
            values
                .iter()
                .flat_map(|&v| (v as i16).to_le_bytes())
                .collect()
        }
    };
    let bounds = if wide { 24 } else { 12 };

    let entities = b"{\n\"classname\" \"worldspawn\"\n}\n\0".to_vec();
    let planes = [floats(&[0.0, 0.0, 1.0, 0.0]), ints(&[2])].concat();
    let mut texture = [ints(&[1, 8]), b"Floor\0garbage..".to_vec()].concat();
    texture.push(0);
    texture.extend(ints(&[16, 16, 40, 0, 0, 0]));
    texture.extend([7; 256]);
    let vertices = floats(&[
        0.0, 0.0, 0.0, 0.0, 32.0, 0.0, 32.0, 32.0, 0.0, 32.0, 0.0, 0.0,
    ]);
    let visibility = vec![0b1];
    let nodes = [
        ints(&[0]),
        short(&[!1, !0]),
        vec![0; bounds],
        short(&[0, 1]),
    ]
    .concat();
    let tex_infos = [
        floats(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        ints(&[0, 0]),
    ]
    .concat();
    let faces = [
        short(&[0, 0]),
        ints(&[0]),
        short(&[4, 0]),
        vec![0, 255, 255, 255],
        ints(&[0]),
    ]
    .concat();
    let lighting = (0..9).collect();
    let clip_nodes = [ints(&[0]), short(&[-1, -2])].concat();
    let leafs = [
        [ints(&[-2, -1]), vec![0; bounds], short(&[0, 0]), vec![0; 4]].concat(),
        [ints(&[-1, 0]), vec![0; bounds], short(&[0, 1]), vec![0; 4]].concat(),
    ]
    .concat();
    let leaf_faces = short(&[0]);
    let edges = short(&[0, 0, 0, 1, 1, 2, 2, 3, 0, 3]);
    let surf_edges = ints(&[1, 2, 3, -4]);
    let models = [floats(&[0.0; 9]), ints(&[0, 0, 0, 0, 1, 0, 1])].concat();

    let lumps: [Vec<u8>; 15] = [
        entities, planes, texture, vertices, visibility, nodes, tex_infos, faces, lighting,
        clip_nodes, leafs, leaf_faces, edges, surf_edges, models,
    ];
    let mut header = if wide { b"BSP2".to_vec() } else { ints(&[29]) };
    let mut body = Vec::new();
    for lump in lumps {
        header.extend(ints(&[124 + body.len() as i32, lump.len() as i32]));
        body.extend(lump);
    }
    [header, body].concat()
}

#[test]
fn reads_both_map_versions() {
    for wide in [false, true] {
        let bsp = Bsp::parse(&small_map(wide), None).unwrap();
        assert_eq!(bsp.entities[0].class(), "worldspawn");
        let texture = bsp.textures[0].as_ref().unwrap();
        assert_eq!(
            (texture.name.as_str(), texture.pixels.len()),
            ("floor", 256)
        );

        let face = &bsp.faces[0];
        assert_eq!(face.vertices[3], [32.0, 0.0, 0.0]);
        let light = face.light.unwrap();
        assert_eq!((light.size, light.layers()), ([3, 3], 1));

        assert_eq!(
            bsp.leafs[bsp.leaf_at([1.0, 1.0, 5.0])].contents,
            Contents::EMPTY
        );
        assert_eq!(
            bsp.leafs[bsp.leaf_at([1.0, 1.0, -5.0])].contents,
            Contents::SOLID
        );
        assert_eq!(bsp.visible_leafs(1), Some(vec![1]));
        assert_eq!(bsp.visible_leafs(0), None);
    }
}

#[test]
fn colored_light_must_match_the_map() {
    let map = small_map(false);
    let mut lit = b"QLIT\x01\0\0\0".to_vec();
    lit.extend(0..27);
    let bsp = Bsp::parse(&map, Some(&lit)).unwrap();
    assert_eq!(bsp.lighting[1], [3, 4, 5]);
    lit.pop();
    assert!(Bsp::parse(&map, Some(&lit)).is_err());
}

/// Damage may go unnoticed, but it must never cause a panic, neither while
/// loading nor when the result is used.
#[test]
fn damaged_maps_never_panic() {
    for wide in [false, true] {
        let good = small_map(wide);
        for len in 0..good.len() {
            let _ = Bsp::parse(&good[..len], None);
        }
        for i in 0..good.len() {
            for value in [0, 1, 0x7f, 0x80, 0xfe, 0xff] {
                let mut bad = good.clone();
                bad[i] = value;
                let Ok(bsp) = Bsp::parse(&bad, None) else {
                    continue;
                };
                for z in [-5.0, 0.0, 5.0] {
                    bsp.visible_leafs(bsp.leaf_at([1.0, 1.0, z]));
                }
                let scene = pmove::Scene {
                    world: bsp.hulls(0),
                    ents: &[],
                };
                let mut state = pmove::PlayerState::default();
                let cmd = pmove::UserCmd {
                    msec: 13,
                    ..Default::default()
                };
                pmove::player_move(&mut state, &cmd, &Default::default(), &scene);
            }
        }
    }
}

#[test]
fn entity_text() {
    let text = "{ \"origin\" \"1 -2 3.5\" // comment\n \"_fog \" \"0.1\" }\n{}";
    let entities = entities::parse(text).unwrap();
    assert_eq!(entities.len(), 2);
    assert_eq!(entities[0].vector("origin"), Some([1.0, -2.0, 3.5]));
    assert_eq!(entities[0].number("_fog"), Some(0.1));
    assert_eq!(entities[0].vector("_fog"), None);
    for bad in ["{", "}", "{ \"a\" }", "{ \"a", "x"] {
        assert!(entities::parse(bad).is_err(), "{bad}");
    }
}
