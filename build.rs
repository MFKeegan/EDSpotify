//! Embeds the icons and manifest in the exe. The GNU toolchain that rustup installs has no
//! resource compiler, so this writes the resource section as an object file.
use std::{env, fs, path::Path};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_MANIFEST: u32 = 24;

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // (id, bytes) for every image and for the groups that list them.
    let (mut icons, mut groups) = (vec![], vec![]);
    for (i, name) in ["assets/app.ico", "assets/ducking.ico"].iter().enumerate() {
        println!("cargo:rerun-if-changed={name}");
        let ico = fs::read(name).unwrap();
        let mut group = ico[..6].to_vec();
        for n in 0..u16_at(&ico, 4) as usize {
            let entry = &ico[6 + n * 16..][..16];
            let (size, offset) = (u32_at(entry, 8), u32_at(entry, 12));
            let id = icons.len() as u32 + 1;
            group.extend(&entry[..12]);
            group.extend((id as u16).to_le_bytes());
            icons.push((id, ico[offset..offset + size].to_vec()));
        }
        groups.push((i as u32 + 1, group));
    }
    println!("cargo:rerun-if-changed=assets/app.manifest");
    let manifest = vec![(1, fs::read("assets/app.manifest").unwrap())];
    let object = object_file(&[
        (RT_ICON, icons),
        (RT_GROUP_ICON, groups),
        (RT_MANIFEST, manifest),
    ]);
    let path = Path::new(&env::var("OUT_DIR").unwrap()).join("icons.o");
    fs::write(&path, object).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

type Resources = [(u32, Vec<(u32, Vec<u8>)>)];

fn object_file(types: &Resources) -> Vec<u8> {
    // Three directory levels (type, id, language), then data entries, then data.
    let count: usize = types.iter().map(|t| t.1.len()).sum();
    let ids_at = 16 + 8 * types.len();
    let langs_at = ids_at + 16 * types.len() + 8 * count;
    let entries_at = langs_at + 24 * count;
    let data_at = entries_at + 16 * count;

    const SUBDIR: u32 = 0x8000_0000;
    let dir = |n: usize| {
        let mut d = vec![0u8; 14];
        d.extend((n as u16).to_le_bytes());
        d
    };
    let put = |v: &mut Vec<u8>, words: &[u32]| words.iter().for_each(|w| v.extend(w.to_le_bytes()));

    let (mut root, mut ids, mut langs) = (dir(types.len()), vec![], vec![]);
    let (mut entries, mut data, mut relocs) = (vec![], vec![], vec![]);
    for (kind, items) in types {
        put(&mut root, &[*kind, SUBDIR | (ids_at + ids.len()) as u32]);
        ids.extend(dir(items.len()));
        for (id, bytes) in items {
            put(&mut ids, &[*id, SUBDIR | (langs_at + langs.len()) as u32]);
            langs.extend(dir(1));
            let entry = (entries_at + entries.len()) as u32;
            put(&mut langs, &[0x409, entry]);
            put(
                &mut entries,
                &[(data_at + data.len()) as u32, bytes.len() as u32, 0, 0],
            );
            // The data address is only known at link time: symbol 0, ADDR32NB.
            put(&mut relocs, &[entry, 0]);
            relocs.extend(3u16.to_le_bytes());
            data.extend(bytes);
            data.resize(data.len().next_multiple_of(8), 0);
        }
    }
    let section = [root, ids, langs, entries, data].concat();

    const HEADERS: usize = 20 + 40;
    let relocs_at = HEADERS + section.len();
    let symbols_at = relocs_at + relocs.len();
    let mut o = vec![];
    o.extend(0x8664u16.to_le_bytes()); // x86-64
    o.extend(1u16.to_le_bytes()); // one section
    put(&mut o, &[0, symbols_at as u32, 1, 0]);
    o.extend(b".rsrc\0\0\0");
    put(
        &mut o,
        &[
            0,
            0,
            section.len() as u32,
            HEADERS as u32,
            relocs_at as u32,
            0,
        ],
    );
    o.extend((count as u16).to_le_bytes());
    o.extend(0u16.to_le_bytes());
    put(&mut o, &[0x4030_0040]); // readable initialised data, 4-byte aligned
    o.extend(section);
    o.extend(relocs);
    o.extend(b".rsrc\0\0\0");
    put(&mut o, &[0]);
    o.extend([1, 0, 0, 0, 3, 0]); // section 1, static, no extra records
    put(&mut o, &[4]); // empty string table
    o
}
