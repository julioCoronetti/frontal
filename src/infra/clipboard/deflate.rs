const MOD_ADLER: u32 = 65_521;

pub fn adler32_update(state: u32, data: &[u8]) -> u32 {
    let mut s1 = state & 0xFFFF;
    let mut s2 = state >> 16;
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            s1 += byte as u32;
            s2 += s1;
        }
        s1 %= MOD_ADLER;
        s2 %= MOD_ADLER;
    }
    (s2 << 16) | s1
}

pub fn adler32(data: &[u8]) -> u32 {
    adler32_update(1, data)
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

struct DeflateBitWriter {
    buf: Vec<u8>,
    bit_buf: u32,
    bit_count: u8,
}

impl DeflateBitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn write_bits(&mut self, bits: u32, count: u8) {
        self.bit_buf |= bits << self.bit_count;
        self.bit_count += count;
        while self.bit_count >= 8 {
            self.buf.push(self.bit_buf as u8);
            self.bit_buf >>= 8;
            self.bit_count -= 8;
        }
    }

    fn write_huffman(&mut self, code: u16, len: u8) {
        let rev = (code.reverse_bits() >> (16 - len)) as u32;
        self.write_bits(rev, len);
    }

    fn write_lit_len(&mut self, sym: u16) {
        match sym {
            0..=143 => self.write_huffman(0x30 + sym, 8),
            144..=255 => self.write_huffman(0x190 + (sym - 144), 9),
            256..=279 => self.write_huffman(sym - 256, 7),
            280..=287 => self.write_huffman(0xc0 + (sym - 280), 8),
            _ => {}
        }
    }

    fn write_match(&mut self, length: usize, distance: usize) {
        let len_u16 = length as u16;
        let len_idx = if len_u16 == 258 {
            28
        } else {
            LEN_BASE
                .partition_point(|&b| b <= len_u16)
                .saturating_sub(1)
        };
        self.write_lit_len(257 + len_idx as u16);
        let extra = LEN_EXTRA[len_idx];
        if extra > 0 {
            self.write_bits((len_u16 - LEN_BASE[len_idx]) as u32, extra);
        }

        let dist_u16 = distance as u16;
        let dist_idx = DIST_BASE
            .partition_point(|&b| b <= dist_u16)
            .saturating_sub(1);
        self.write_huffman(dist_idx as u16, 5);
        let d_extra = DIST_EXTRA[dist_idx];
        if d_extra > 0 {
            self.write_bits((dist_u16 - DIST_BASE[dist_idx]) as u32, d_extra);
        }
    }

    fn finish_bits(&mut self) {
        if self.bit_count > 0 {
            self.buf.push(self.bit_buf as u8);
            self.bit_buf = 0;
            self.bit_count = 0;
        }
    }
}

#[inline]
fn filtered_byte_at(rgba: &[u8], row_bytes: usize, stride: usize, pos: usize) -> u8 {
    let col = pos % stride;
    if col == 0 {
        0
    } else {
        rgba[(pos / stride) * row_bytes + (col - 1)]
    }
}

fn match_len_at(
    rgba: &[u8],
    row_bytes: usize,
    stride: usize,
    total_len: usize,
    pos: usize,
    dist: usize,
) -> usize {
    let max_len = (total_len - pos).min(258);
    let mut len = 0usize;
    while len < max_len
        && filtered_byte_at(rgba, row_bytes, stride, pos + len)
            == filtered_byte_at(rgba, row_bytes, stride, pos + len - dist)
    {
        len += 1;
    }
    len
}

pub(crate) fn compress_rgba_zlib(rgba: &[u8], row_bytes: usize, height: usize) -> Vec<u8> {
    let stride = row_bytes + 1;
    let total_len = stride * height;
    let mut adler = 1u32;
    for row in rgba.chunks_exact(row_bytes) {
        adler = adler32_update(adler, &[0]);
        adler = adler32_update(adler, row);
    }

    let mut writer = DeflateBitWriter::with_capacity((total_len / 2).max(64));
    writer.buf.push(0x78);
    writer.buf.push(0x01);
    writer.write_bits(0b011, 3);

    const HASH_BITS: usize = 12;
    const HASH_SIZE: usize = 1 << HASH_BITS;
    let mut head = vec![u32::MAX; HASH_SIZE];

    let hash3 = |pos: usize| -> usize {
        let b0 = filtered_byte_at(rgba, row_bytes, stride, pos) as usize;
        let b1 = filtered_byte_at(rgba, row_bytes, stride, pos + 1) as usize;
        let b2 = filtered_byte_at(rgba, row_bytes, stride, pos + 2) as usize;
        ((b0 << 10) ^ (b1 << 5) ^ b2) & (HASH_SIZE - 1)
    };

    let mut pos = 0usize;
    while pos < total_len {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;

        if pos + 3 <= total_len {
            let candidates = [1usize, 4usize, stride];
            for dist in candidates {
                if dist <= pos && dist <= 32_768 {
                    let len = match_len_at(rgba, row_bytes, stride, total_len, pos, dist);
                    if len > best_len {
                        best_len = len;
                        best_dist = dist;
                    }
                }
            }
            let h = hash3(pos);
            let prev = head[h];
            head[h] = pos as u32;
            if prev != u32::MAX {
                let dist = pos - prev as usize;
                if dist > 0 && dist <= 32_768 && best_len < 258 {
                    let len = match_len_at(rgba, row_bytes, stride, total_len, pos, dist);
                    if len > best_len {
                        best_len = len;
                        best_dist = dist;
                    }
                }
            }
        }

        if best_len >= 3 {
            writer.write_match(best_len, best_dist);
            let step_end = (pos + best_len).min(total_len.saturating_sub(2));
            let mut p = pos + 1;
            while p < step_end {
                head[hash3(p)] = p as u32;
                p += 1;
            }
            pos += best_len;
        } else {
            let byte = filtered_byte_at(rgba, row_bytes, stride, pos);
            writer.write_lit_len(byte as u16);
            pos += 1;
        }
    }

    writer.write_lit_len(256);
    writer.finish_bits();
    writer.buf.extend_from_slice(&adler.to_be_bytes());
    writer.buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inflate_fixed_zlib(zlib: &[u8]) -> Vec<u8> {
        let payload = &zlib[2..zlib.len() - 4];
        let mut bit_pos = 0usize;
        let read_bits = |pos: &mut usize, count: usize| -> u32 {
            let mut val = 0u32;
            for i in 0..count {
                let b = (payload[*pos / 8] >> (*pos % 8)) & 1;
                val |= (b as u32) << i;
                *pos += 1;
            }
            val
        };
        let read_msb = |pos: &mut usize, count: usize| -> u32 {
            let mut val = 0u32;
            for _ in 0..count {
                let b = (payload[*pos / 8] >> (*pos % 8)) & 1;
                val = (val << 1) | (b as u32);
                *pos += 1;
            }
            val
        };
        assert_eq!(read_bits(&mut bit_pos, 3), 0b011);
        let mut out = Vec::new();
        loop {
            let c7 = read_msb(&mut bit_pos, 7);
            let sym = if c7 <= 0b001_0111 {
                256 + c7
            } else {
                let c8 = (c7 << 1) | read_msb(&mut bit_pos, 1);
                if (0x30..=0xBF).contains(&c8) {
                    c8 - 0x30
                } else if (0xC0..=0xC7).contains(&c8) {
                    280 + (c8 - 0xC0)
                } else {
                    let c9 = (c8 << 1) | read_msb(&mut bit_pos, 1);
                    144 + (c9 - 0x190)
                }
            };
            if sym < 256 {
                out.push(sym as u8);
            } else if sym == 256 {
                break;
            } else {
                let li = (sym - 257) as usize;
                let len = LEN_BASE[li] as usize
                    + read_bits(&mut bit_pos, LEN_EXTRA[li] as usize) as usize;
                let di = read_msb(&mut bit_pos, 5) as usize;
                let dist = DIST_BASE[di] as usize
                    + read_bits(&mut bit_pos, DIST_EXTRA[di] as usize) as usize;
                for _ in 0..len {
                    let b = out[out.len() - dist];
                    out.push(b);
                }
            }
        }
        out
    }

    fn expected_filtered(rgba: &[u8], row_bytes: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(rgba.len() + rgba.len() / row_bytes);
        for row in rgba.chunks_exact(row_bytes) {
            out.push(0);
            out.extend_from_slice(row);
        }
        out
    }

    #[test]
    fn compress_rgba_zlib_handles_1x1_incompressible_and_long_distance() {
        let px1 = vec![144, 200, 255, 180];
        let z1 = compress_rgba_zlib(&px1, 4, 1);
        assert_eq!(inflate_fixed_zlib(&z1), vec![0, 144, 200, 255, 180]);

        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let rand_rgba: Vec<u8> = (0..(32 * 32 * 4))
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                ((state >> 32) as u8) | 0x80
            })
            .collect();
        let zr = compress_rgba_zlib(&rand_rgba, 32 * 4, 32);
        assert_eq!(
            inflate_fixed_zlib(&zr),
            expected_filtered(&rand_rgba, 32 * 4)
        );

        let (w, h) = (128usize, 96usize);
        let mut wide_rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let band = y % 48;
            for x in 0..w {
                let v = ((band * 131 + x * 17) & 0xFF) as u8;
                wide_rgba.extend_from_slice(&[v, v.wrapping_add(64), v.wrapping_add(144), 255]);
            }
        }
        let zw = compress_rgba_zlib(&wide_rgba, w * 4, h);
        assert_eq!(
            inflate_fixed_zlib(&zw),
            expected_filtered(&wide_rgba, w * 4)
        );
        assert!(zw.len() < wide_rgba.len() / 2);
    }
}
