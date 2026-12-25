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
