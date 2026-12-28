use frontal::core::gzip::inflate_gzip;

struct BitWriter {
    bytes: Vec<u8>,
    buf: u64,
    count: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            buf: 0,
            count: 0,
        }
    }

    fn write_lsb(&mut self, val: u32, bits: u8) {
        for i in 0..bits {
            let bit = (val >> i) & 1;
            self.push_bit(bit);
        }
    }

    fn write_msb(&mut self, val: u32, bits: u8) {
        for i in 0..bits {
            let bit = (val >> (bits - 1 - i)) & 1;
            self.push_bit(bit);
        }
    }

    fn push_bit(&mut self, bit: u32) {
        self.buf |= u64::from(bit) << self.count;
        self.count += 1;
        if self.count == 8 {
            self.bytes.push(self.buf as u8);
            self.buf = 0;
            self.count = 0;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.buf as u8);
        }
        self.bytes
    }
}

fn wrap_gzip(flags: u8, extra: &[u8], deflate: &[u8]) -> Vec<u8> {
    let mut raw = vec![0x1f, 0x8b, 0x08, flags, 0, 0, 0, 0, 0, 0];
    raw.extend_from_slice(extra);
    raw.extend_from_slice(deflate);
    raw.extend_from_slice(&[0; 8]);
    raw
}

fn write_uniform_cl_header(bw: &mut BitWriter, hlit: u32, hdist: u32) {
    bw.write_lsb(1, 1);
    bw.write_lsb(2, 2);
    bw.write_lsb(hlit - 257, 5);
    bw.write_lsb(hdist - 1, 5);
    bw.write_lsb(19 - 4, 4);
    for _ in 0..19 {
        bw.write_lsb(5, 3);
    }
}

#[test]
fn gzip_header_exact_18_bytes_fextra_without_fname_and_nonzero_align_bits() {
    let empty_18 = wrap_gzip(0, &[], &[]);
    assert_eq!(empty_18.len(), 18);
    assert_eq!(
        inflate_gzip(&empty_18).unwrap_err(),
        "unexpected end of deflate stream"
    );

    let stored_hi = [0x01, 2, 0, !2u8, 0xff, b'h', b'i'];
    let with_fextra = wrap_gzip(0x04, &[3, 0, b'X', b'Y', b'Z'], &stored_hi);
    assert_eq!(inflate_gzip(&with_fextra).unwrap(), b"hi");

    let stored_nonzero_pad = [0xf9, 2, 0, !2u8, 0xff, b'h', b'i'];
    let padded = wrap_gzip(0, &[], &stored_nonzero_pad);
    assert_eq!(inflate_gzip(&padded).unwrap(), b"hi");
}

#[test]
fn gzip_dynamic_huffman_accepts_max_15_bit_codes() {
    let mut bw = BitWriter::new();
    write_uniform_cl_header(&mut bw, 257, 1);

    for len in 1..=14u32 {
        bw.write_msb(len, 5);
    }
    bw.write_msb(18, 5);
    bw.write_lsb(51 - 11, 7);
    bw.write_msb(15, 5);
    bw.write_msb(18, 5);
    bw.write_lsb(138 - 11, 7);
    bw.write_msb(18, 5);
    bw.write_lsb(52 - 11, 7);
    bw.write_msb(15, 5);
    bw.write_msb(0, 5);

    bw.write_msb(0x7ffe, 15);
    bw.write_msb(0x7fff, 15);

    let gz = wrap_gzip(0, &[], &bw.finish());
    assert_eq!(inflate_gzip(&gz).unwrap(), b"A");
}

#[test]
fn gzip_dynamic_tables_enforce_sym_16_17_and_18_exact_and_overflow_bounds() {
    let mut exact16 = BitWriter::new();
    write_uniform_cl_header(&mut exact16, 257, 3);
    exact16.write_msb(18, 5);
    exact16.write_lsb(65 - 11, 7);
    exact16.write_msb(1, 5);
    exact16.write_msb(18, 5);
    exact16.write_lsb(138 - 11, 7);
    exact16.write_msb(18, 5);
    exact16.write_lsb(52 - 11, 7);
    exact16.write_msb(1, 5);
    exact16.write_msb(16, 5);
    exact16.write_lsb(0, 2);
    exact16.write_msb(0, 1);
    exact16.write_msb(1, 1);
    let gz16 = wrap_gzip(0, &[], &exact16.finish());
    assert_eq!(inflate_gzip(&gz16).unwrap(), b"A");

    let mut over17 = BitWriter::new();
    write_uniform_cl_header(&mut over17, 257, 1);
    over17.write_msb(18, 5);
    over17.write_lsb(138 - 11, 7);
    over17.write_msb(18, 5);
    over17.write_lsb(117 - 11, 7);
    over17.write_msb(17, 5);
    over17.write_lsb(2, 3);
    let gz17 = wrap_gzip(0, &[], &over17.finish());
    assert_eq!(
        inflate_gzip(&gz17).unwrap_err(),
        "huffman zero repeat overflow"
    );

    let mut over18 = BitWriter::new();
    write_uniform_cl_header(&mut over18, 257, 1);
    over18.write_msb(18, 5);
    over18.write_lsb(138 - 11, 7);
    over18.write_msb(18, 5);
    over18.write_lsb(112 - 11, 7);
    over18.write_msb(18, 5);
    over18.write_lsb(2, 7);
    let gz18 = wrap_gzip(0, &[], &over18.finish());
    assert_eq!(
        inflate_gzip(&gz18).unwrap_err(),
        "huffman long zero repeat overflow"
    );
}

#[test]
fn gzip_huffman_back_reference_enforces_exact_and_oob_distance() {
    let mut valid = BitWriter::new();
    valid.write_lsb(1, 1);
    valid.write_lsb(1, 2);
    valid.write_msb(0x30 + 65, 8);
    valid.write_msb(1, 7);
    valid.write_msb(0, 5);
    valid.write_msb(0, 7);
    let gz_valid = wrap_gzip(0, &[], &valid.finish());
    assert_eq!(inflate_gzip(&gz_valid).unwrap(), b"AAAA");

    let mut oob = BitWriter::new();
    oob.write_lsb(1, 1);
    oob.write_lsb(1, 2);
    oob.write_msb(0x30 + 65, 8);
    oob.write_msb(1, 7);
    oob.write_msb(1, 5);
    oob.write_msb(0, 7);
    let gz_oob = wrap_gzip(0, &[], &oob.finish());
    assert_eq!(
        inflate_gzip(&gz_oob).unwrap_err(),
        "deflate back-reference out of bounds"
    );
}
