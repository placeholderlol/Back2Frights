use back2frights_packfile::assets::{DataTable, DataTableError, DataTableVersion, HunkFile};

fn push_chunk(out: &mut Vec<u8>, tag: u32, payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_hunk_with_resource(class: &[u8], name: &[u8], children: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    push_chunk(&mut out, 0x04_0070, &[0u8; 0x250]);

    let mut open = Vec::new();
    open.extend_from_slice(&0u32.to_le_bytes());
    open.extend_from_slice(&(children.len() as u16).to_le_bytes());
    open.extend_from_slice(&((class.len() + 1) as u16).to_le_bytes());
    open.extend_from_slice(&((name.len() + 1) as u16).to_le_bytes());
    open.extend_from_slice(class);
    open.push(0);
    open.extend_from_slice(name);
    open.push(0);
    push_chunk(&mut out, 0x04_0071, &open);

    for (tag, payload) in children {
        push_chunk(&mut out, *tag, payload);
    }
    push_chunk(&mut out, 0x04_0072, &[]);
    out
}

fn build_synthetic_datatable(tag: u32) -> Vec<u8> {
    // 2 rows, 3 column hashes, 16 bytes per row:
    // +0x00: C-string ptr, +0x04: u32 id, +0x08: f32 duration, +0x0c: u8 flag, +0x0d: u8 mode, +0x0e: u16 pad
    let row_count = 2u32;
    let col_count = 3u32;
    let row_ptrs_off = 16u32;
    let col_hashes_off = row_ptrs_off + row_count * 4; // 24
    let rows_start = col_hashes_off + col_count * 4; // 36
    let row_stride = 16u32;
    let strings_start = rows_start + row_count * row_stride; // 68

    let s0 = b"IntroShotA\0";
    let s1 = b"IntroShotB\0";
    let s0_off = strings_start;
    let s1_off = strings_start + s0.len() as u32;

    let mut c0 = Vec::new();
    c0.extend_from_slice(&row_count.to_le_bytes());
    c0.extend_from_slice(&row_ptrs_off.to_le_bytes());
    c0.extend_from_slice(&col_count.to_le_bytes());
    c0.extend_from_slice(&col_hashes_off.to_le_bytes());

    // Row pointers
    c0.extend_from_slice(&rows_start.to_le_bytes());
    c0.extend_from_slice(&(rows_start + row_stride).to_le_bytes());

    // Column hashes
    c0.extend_from_slice(&0x1111_2222u32.to_le_bytes());
    c0.extend_from_slice(&0x3333_4444u32.to_le_bytes());
    c0.extend_from_slice(&0x5555_6666u32.to_le_bytes());

    // Row 0
    c0.extend_from_slice(&s0_off.to_le_bytes());
    c0.extend_from_slice(&42u32.to_le_bytes());
    c0.extend_from_slice(&2.5f32.to_le_bytes());
    c0.push(1);
    c0.push(2);
    c0.extend_from_slice(&0x1234u16.to_le_bytes());

    // Row 1 (NULL string ptr at +0x00 to test Ok(None))
    c0.extend_from_slice(&s1_off.to_le_bytes());
    c0.extend_from_slice(&99u32.to_le_bytes());
    c0.extend_from_slice(&4.75f32.to_le_bytes());
    c0.push(0);
    c0.push(1);
    c0.extend_from_slice(&0x5678u16.to_le_bytes());

    // String pool
    c0.extend_from_slice(s0);
    c0.extend_from_slice(s1);

    let relocs: [u32; 6] = [
        4,
        12,
        row_ptrs_off,
        row_ptrs_off + 4,
        rows_start,
        rows_start + row_stride,
    ];
    let mut c1 = Vec::new();
    c1.extend_from_slice(&(0x0100_0000u32 | relocs.len() as u32).to_le_bytes());
    for r in relocs {
        c1.extend_from_slice(&r.to_le_bytes());
    }

    build_hunk_with_resource(
        b"TSEDataTable",
        b"SyntheticTable",
        &[(tag, c0), (0x04_0002, c1)],
    )
}

#[test]
fn parses_both_041083_and_042083_datatables() {
    for (tag, expected_version) in [
        (0x04_1083, DataTableVersion::V041083),
        (0x04_2083, DataTableVersion::V042083),
    ] {
        let bytes = build_synthetic_datatable(tag);
        let hunk = HunkFile::parse(&bytes).unwrap();
        let resource = hunk.resources().next().unwrap().unwrap();
        let table = DataTable::parse(&resource).unwrap();

        assert_eq!(table.version, expected_version);
        assert_eq!(table.name, "SyntheticTable");
        assert_eq!(table.row_count(), 2);
        assert_eq!(table.column_count(), 3);
        assert_eq!(table.row_stride(), 16);
        assert_eq!(
            table.column_hashes(),
            &[0x1111_2222, 0x3333_4444, 0x5555_6666]
        );
        assert_eq!(table.relocation_offsets().len(), 6);

        assert_eq!(table.read_c_str_ptr(0, 0).unwrap(), Some("IntroShotA"));
        assert_eq!(table.read_u32(0, 4), Some(42));
        assert_eq!(table.read_f32(0, 8), Some(2.5));
        assert_eq!(table.read_u8(0, 12), Some(1));
        assert_eq!(table.read_u8(0, 13), Some(2));
        assert_eq!(table.read_u16(0, 14), Some(0x1234));

        assert_eq!(table.read_c_str_ptr(1, 0).unwrap(), Some("IntroShotB"));
        assert_eq!(table.read_u32(1, 4), Some(99));
        assert_eq!(table.read_f32(1, 8), Some(4.75));
        assert_eq!(table.read_c_str_ptr(2, 0).unwrap(), None);
    }
}

#[test]
fn rejects_wrong_class_and_malformed_relocations() {
    let wrong_class =
        build_hunk_with_resource(b"StringTable", b"Wrong", &[(0x04_2083, vec![0; 16])]);
    let hunk = HunkFile::parse(&wrong_class).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    assert_eq!(DataTable::parse(&res), Err(DataTableError::WrongClass));

    let bad_reloc = build_hunk_with_resource(
        b"TSEDataTable",
        b"BadReloc",
        &[
            (0x04_2083, vec![0; 16]),
            (0x04_0002, vec![1, 0, 0, 1, 0xFF, 0x00, 0x00, 0x00]),
        ],
    );
    let hunk = HunkFile::parse(&bad_reloc).unwrap();
    let res = hunk.resources().next().unwrap().unwrap();
    assert_eq!(
        DataTable::parse(&res),
        Err(DataTableError::InvalidRelocation)
    );
}
