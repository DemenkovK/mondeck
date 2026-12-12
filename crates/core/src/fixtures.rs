//! Data captured from real hardware, shared by the unit tests.

/// Capabilities string of an LG 38WR85QC, read over USB-C.
pub(crate) const LG_CAPABILITIES: &str = "(prot(monitor)type(lcd)model(WK95U)cmds(01 02 03 0C E3 F3)\
    vcp(02 04 05 08 10 12 14(05 08 0B ) 16 18 1A 52 60(11 12 0F 10 ) AC AE B2 B6 C0 C6 C8 C9 \
    D6(01 04) DF 62 8D F4 F5(01 02 03 04) F6(00 01 02) 4D 4E 4F \
    15(01 06 11 13 14 15 18 19 20 22 23 24 28 29 32 48) F7(00 01 02 03) F8(00 01) F9 \
    E4 E5 E6 E7 E8 E9 EA EB EF FA(00 01) FD(00 01) FE(00 01 02) FF)mccs_ver(2.1)mswhql(1))";

/// EDID base block of an LG 38WR85QC read over USB-C, with both serial
/// numbers replaced and the checksum recomputed.
pub(crate) const LG_EDID: &str = "\
    00ffffffffffff001e6dd4774523010001220104b5582578f942f5b04f42ab25\
    0f5054210900d1c06140454081c001010101010101013dc200a0f0403a603020\
    3a00706f3100001a000000fd003090fafa63010a202020202020000000fc004c\
    4720554c545241574944450a000000ff003030305445535430303030300a02a6";

pub(crate) fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("hex digits are ASCII");
            u8::from_str_radix(pair, 16).expect("filtered to hex digits")
        })
        .collect()
}
