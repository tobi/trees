use serde_json::json;
use treegen::*;
fn validate(m: &Model) {
    assert!(m.triangles() > 0);
    for (_, s) in m.parts() {
        let n = s.positions.len();
        assert_eq!((s.normals.len(), s.uv.len(), s.colors.len()), (n, n, n));
        assert_eq!(s.indices.len() % 3, 0);
        assert!(s.indices.iter().all(|i| (*i as usize) < n));
        assert!(
            s.positions
                .iter()
                .flatten()
                .chain(s.normals.iter().flatten())
                .all(|x| x.is_finite())
        );
        assert!(s.colors.iter().flatten().all(|x| (0.0..=1.0).contains(x)));
    }
}
#[test]
fn catalog_coverage() {
    assert_eq!(catalog().len(), 1444);
    for s in catalog() {
        assert_eq!(s.recipe["species"], s.name);
        validate(&generate(&s.recipe, 2));
    }
}
#[test]
fn seed_and_density() {
    let mut p = catalog()[0].recipe.clone();
    let a = generate(&p, 1);
    assert!(a == generate(&p, 1));
    p["density"] = 0.into();
    let winter = generate(&p, 1);
    assert!(winter.wood == a.wood && winter.foliage.indices.is_empty());
    p["seed"] = 42.into();
    assert!(generate(&p, 1).wood != a.wood);
}
#[test]
fn levels_and_exports() {
    let p = resolve(json!({"species":"English Oak","seed":42})).unwrap();
    let mut last = usize::MAX;
    for lod in 0..=2 {
        let m = generate(&p, lod);
        validate(&m);
        assert!(m.triangles() < last);
        last = m.triangles();
        let bytes = export::glb(&m, &p).unwrap();
        assert_eq!(&bytes[0..4], b"glTF");
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize,
            bytes.len()
        );
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let meta: serde_json::Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        assert_eq!(meta["nodes"][0]["extras"]["recipe"], p);
    }
}
#[test]
fn drawing() {
    let mut p = resolve(json!({"species":"English Oak","branches":0})).unwrap();
    let bare = generate(&p, 2);
    p["branchSketch"] = json!({"branches":[{"t":0.45,"points":[[0.4,0.1,0.0]]}]});
    let grown = generate(&p, 2);
    validate(&grown);
    assert!(grown.triangles() > bare.triangles());
}
#[test]
fn conditions() {
    let mut p = catalog()[0].recipe.clone();
    for habit in HABITS {
        p["habit"] = json!(habit);
        let m = generate(&p, 2);
        validate(&m);
        if matches!(habit, "dead" | "winter" | "charred") {
            assert!(m.foliage.indices.is_empty())
        }
    }
}
