use formats::Md5;
use formats::mdl::{Mdl, flags};

/// One triangle seen from the back, a skin of 4 by 2, a single frame and a
/// group of two poses.
fn model() -> Vec<u8> {
    let mut data = b"IDPO".to_vec();
    let int = |data: &mut Vec<u8>, values: &[i32]| {
        data.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    };
    let float = |data: &mut Vec<u8>, values: &[f32]| {
        data.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    };
    int(&mut data, &[6]);
    float(
        &mut data,
        &[1.0, 1.0, 2.0, 0.0, 0.0, -24.0, 50.0, 0.0, 0.0, 0.0],
    );
    int(&mut data, &[1, 4, 2, 3, 1, 2, 0, 8]);
    float(&mut data, &[1.0]);
    int(&mut data, &[0]);
    data.extend(0..8);
    int(&mut data, &[1, 0, 0, 0, 1, 1, 0, 1, 0]);
    int(&mut data, &[0, 0, 1, 2]);
    let pose = |data: &mut Vec<u8>, value: u8| {
        data.extend([0; 24]);
        data.extend([value; 12]);
    };
    int(&mut data, &[0]);
    pose(&mut data, 1);
    int(&mut data, &[1, 2]);
    data.extend([0; 8]);
    float(&mut data, &[0.2, 0.4]);
    pose(&mut data, 2);
    pose(&mut data, 3);
    data
}

#[test]
fn reads_poses_and_mirrors_the_back() {
    let mdl = Mdl::parse(&model()).unwrap();
    assert_eq!(mdl.flags, flags::ROTATES);
    assert_eq!(mdl.skins, [[0, 1, 2, 3, 4, 5, 6, 7]]);
    assert_eq!(mdl.triangles[0].map(|c| c.texel), [[2, 0], [1, 1], [1, 0]]);
    assert_eq!(mdl.frames[1].poses, 1..3);
    assert_eq!(mdl.frames[1].interval, 0.2);
    assert_eq!(mdl.poses[2], [[3; 4]; 3]);
}

#[test]
fn damaged_models_never_panic() {
    let good = model();
    for len in 0..good.len() {
        assert!(Mdl::parse(&good[..len]).is_err());
    }
    for at in 0..good.len() {
        for value in [0, 1, 0x7f, 0xff] {
            let mut bad = good.clone();
            bad[at] = value;
            let _ = Mdl::parse(&bad);
        }
    }
}

/// One triangle on the second of two joints, which moves up in the second
/// frame and turns by a right angle around the vertical axis in the third.
const MESH: &str = r#"MD5Version 10 // made by hand
commandline ""
numJoints 2
numMeshes 1
joints {
  "root" -1 ( 0 0 0 ) ( 0 0 0 )
  "arm" 0 ( 10 0 0 ) ( 0 0 0 )
}
mesh {
  shader "test"
  numverts 3
  vert 0 ( 0 0 ) 0 1
  vert 1 ( 0 1 ) 1 1
  vert 2 ( 1 0.5 ) 2 2
  numtris 1
  tri 0 0 2 1
  numweights 4
  weight 0 1 1 ( 0 0 0 )
  weight 1 1 1 ( 2 0 0 )
  weight 2 1 0.5 ( 0 4 0 )
  weight 3 0 0.5 ( 10 4 0 )
}
"#;

const ANIMATION: &str = r#"MD5Version 10
commandline ""
numFrames 3
numJoints 2
frameRate 24
numAnimatedComponents 2
hierarchy {
  "root" -1 0 0 //
  "arm" 0 36 0 //
}
bounds {
  ( 0 0 0 ) ( 0 0 0 )
}
baseframe {
  ( 0 0 0 ) ( 0 0 0 )
  ( 10 0 0 ) ( 0 0 0 )
}
frame 0 { 0 0 }
frame 1 { 6 0 }
frame 2 { 0 -0.70710678 }
"#;

fn skin() -> Vec<Vec<u8>> {
    vec![[&[2, 0, 0, 0, 1, 0, 0, 0][..], &[7, 8]].concat()]
}

#[test]
fn skeletons_move_detailed_models() {
    let still = Md5::parse(MESH.as_bytes(), None, &[skin()]).unwrap();
    assert_eq!(still.skin_size, [2, 1]);
    assert_eq!(still.skins, [[[7, 8]]]);
    assert_eq!(still.poses.len(), 1);

    let md5 = Md5::parse(MESH.as_bytes(), Some(ANIMATION.as_bytes()), &[skin()]).unwrap();
    assert_eq!(md5.poses[0], still.poses[0]);
    let check = |frame: usize, expected: [[f32; 3]; 3]| {
        for (vertex, expected) in md5.poses[frame].iter().zip(expected) {
            let distance = (0..3).map(|i| (vertex.position[i] - expected[i]).abs());
            assert!(distance.sum::<f32>() < 1e-4, "{frame}: {vertex:?}");
        }
    };
    check(0, [[10.0, 0.0, 0.0], [12.0, 0.0, 0.0], [10.0, 4.0, 0.0]]);
    check(1, [[10.0, 0.0, 6.0], [12.0, 0.0, 6.0], [10.0, 4.0, 3.0]]);
    check(2, [[10.0, 0.0, 0.0], [10.0, 2.0, 0.0], [8.0, 2.0, 0.0]]);
    for vertex in md5.poses.iter().flatten() {
        assert!(vertex.normal[2] > 0.99, "{vertex:?}");
    }
}

#[test]
fn damaged_detailed_models_never_panic() {
    let parse = |mesh: &str, animation: &str| {
        Md5::parse(mesh.as_bytes(), Some(animation.as_bytes()), &[skin()])
    };
    for (text, is_mesh) in [(MESH, true), (ANIMATION, false)] {
        let parse = |text: &str| {
            if is_mesh {
                parse(text, ANIMATION)
            } else {
                parse(MESH, text)
            }
        };
        for len in 0..text.trim_end().len() {
            assert!(parse(&text[..len]).is_err(), "{len}");
        }
        for (start, word) in text.match_indices(|c: char| c.is_ascii_digit()) {
            for bad in ["-1", "9", "99999999", "NaN", "}"] {
                let end = start + word.len();
                let _ = parse(&format!("{}{bad}{}", &text[..start], &text[end..]));
            }
        }
    }
    assert!(Md5::parse(MESH.as_bytes(), None, &[]).is_err());
    assert!(Md5::parse(MESH.as_bytes(), None, &[vec![]]).is_err());
}
