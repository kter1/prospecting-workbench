//! Compact release manifest from the public STAC items linked by
//! https://stac.overturemaps.org/2026-12-16.0/places/place/collection.json
//! Includes every file intersecting any US state or DC. URLs are built locally.
use super::geography::Bounds;
pub(super) struct File {
    pub id: u8,
    pub name: &'static str,
    pub size: u64,
    pub bounds: Bounds,
}
#[rustfmt::skip]
pub(super) const FILES: &[File] = &[
    File { id: 1, name: "part-00001-1891bcaa-df8b-55ee-8e3c-68ac8e279ed4-c000.zstd.parquet", size: 883966638, bounds: Bounds([-120.65520477294922, 29.022001266479492, -76.2182388305664, 34.99576187133789]) },
    File { id: 2, name: "part-00002-41b42bc2-3303-5ce2-bb63-101ca4128dfb-c000.zstd.parquet", size: 886815306, bounds: Bounds([-179.81707763671875, 34.99576187133789, -87.98231506347656, 81.75200653076172]) },
    File { id: 3, name: "part-00003-b12678f2-83be-53d9-abff-8fcb97ebb400-c000.zstd.parquet", size: 889989564, bounds: Bounds([-87.9823226928711, 34.995765686035156, -75.11848449707031, 82.78334045410156]) },
    File { id: 0, name: "part-00000-38f6937b-ac4b-59f2-ac5e-47ee3b5a3374-c000.zstd.parquet", size: 816457739, bounds: Bounds([-179.99806213378906, -84.9901123046875, -75.11854553222656, 29.022003173828125]) },
    File { id: 6, name: "part-00006-8e461ba2-4cc0-53da-b0b0-58b747e10e1c-c000.zstd.parquet", size: 827696890, bounds: Bounds([-75.11847686767578, 40.76906967163086, -1.2965199947357178, 83.57147979736328]) },
    File { id: 5, name: "part-00005-e973ebe2-316f-57d7-92d6-f2a3a03d5af4-c000.zstd.parquet", size: 801746762, bounds: Bounds([-75.11849212646484, -17.786060333251953, 4.485272407531738, 40.769073486328125]) },
    File { id: 15, name: "part-00015-5869a337-1c30-5f8b-b560-94c22616ff97-c000.zstd.parquet", size: 793874911, bounds: Bounds([105.81936645507812, 19.11419677734375, 179.95555114746094, 77.10000610351562]) },
];
