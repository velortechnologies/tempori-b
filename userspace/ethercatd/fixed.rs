// Fixed layout metadata, not drive control. TGZ native RPDO/TPDO:
// https://tgd-hw.github.io/tgmanGH/en/Manual/CZ/SW/COEFW/md/objects.html
pub fn sizes(id: [u32; 3], maps: [u32; 2]) -> Option<[u16; 2]> {
    match (id, maps) {
        ([0x666, 9, 10], [0x1721, 0x1b21]) => Some([44, 44]),
        _ => None,
    }
}
#[cfg(test)]
#[test]
fn exact() {
    assert_eq!(sizes([0x666, 9, 10], [0x1721, 0x1b21]), Some([44, 44]));
    assert_eq!(sizes([0x666, 9, 11], [0x1721, 0x1b21]), None);
    assert_eq!(sizes([0x666, 9, 10], [0x1701, 0x1b01]), None);
}
