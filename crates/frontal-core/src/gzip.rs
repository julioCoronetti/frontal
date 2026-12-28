const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_HUFFMAN_BITS: usize = 15;

const CODE_LEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];

const LENGTH_EXTRA: [u8; 29] = [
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

pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    let mut padding = 0u8;

    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            padding = padding.saturating_add(1);
            if padding > 2 {
                return Err(String::from("invalid base64 padding"));
            }
            continue;
        }
        if padding > 0 {
            return Err(String::from("unexpected data after base64 padding"));
        }
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(String::from("invalid base64 character")),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

pub fn inflate_gzip(input: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() < 18 {
        return Err(String::from("gzip input truncated"));
    }
    if input[0] != 0x1f || input[1] != 0x8b || input[2] != 0x08 {
        return Err(String::from("invalid gzip header"));
    }
    let flags = input[3];
    let mut pos = 10usize;

    if flags & 0x04 != 0 {
        let xlen = u16::from_le_bytes([input[pos], input[pos + 1]]) as usize;
        pos = pos
            .checked_add(2 + xlen)
            .ok_or_else(|| String::from("gzip extra header overflow"))?;
    }
    if flags & 0x08 != 0 {
        pos = skip_cstring(input, pos)?;
    }
    if flags & 0x10 != 0 {
        pos = skip_cstring(input, pos)?;
    }
    if flags & 0x02 != 0 {
        pos = pos
            .checked_add(2)
            .ok_or_else(|| String::from("gzip header crc overflow"))?;
    }
    if pos + 8 > input.len() {
        return Err(String::from("gzip stream truncated"));
    }
    inflate_deflate(&input[pos..input.len() - 8])
}

fn skip_cstring(input: &[u8], pos: usize) -> Result<usize, String> {
    let tail = input
        .get(pos..)
        .ok_or_else(|| String::from("unterminated gzip header string"))?;
    let nul = tail
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| String::from("unterminated gzip header string"))?;
    Ok(pos + nul + 1)
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit_buf: u64,
    bit_count: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure_bits(&mut self, count: u8) -> Result<(), String> {
        while self.bit_count < count {
            let byte = *self
                .data
                .get(self.pos)
                .ok_or_else(|| String::from("unexpected end of deflate stream"))?;
            self.pos += 1;
            self.bit_buf |= u64::from(byte) << self.bit_count;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, count: u8) -> Result<u32, String> {
        if count == 0 {
            return Ok(0);
        }
        self.ensure_bits(count)?;
        let mask = (1u64 << count) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= count;
        self.bit_count -= count;
        Ok(val)
    }

    fn read_bit(&mut self) -> Result<u32, String> {
        self.read_bits(1)
    }

    fn align_byte(&mut self) {
        let discard = self.bit_count % 8;
        self.bit_buf >>= discard;
        self.bit_count -= discard;
    }

    fn read_aligned_bytes(&mut self, len: usize, out: &mut Vec<u8>) -> Result<(), String> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| String::from("deflate stored block overflow"))?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| String::from("truncated deflate stored block"))?;
        out.extend_from_slice(slice);
        self.pos = end;
        Ok(())
    }
}

struct HuffmanTable {
    counts: [u16; MAX_HUFFMAN_BITS + 1],
    first_code: [u32; MAX_HUFFMAN_BITS + 1],
    first_symbol: [usize; MAX_HUFFMAN_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; MAX_HUFFMAN_BITS + 1];
        for &len in lengths {
            let len_usize = usize::from(len);
            if len_usize > MAX_HUFFMAN_BITS {
                return Err(String::from("huffman code length exceeds limit"));
            }
            if len_usize > 0 {
                counts[len_usize] = counts[len_usize].saturating_add(1);
            }
        }

        let mut first_code = [0u32; MAX_HUFFMAN_BITS + 1];
        let mut first_symbol = [0usize; MAX_HUFFMAN_BITS + 1];
        let mut code = 0u32;
        let mut total = 0usize;
        for bits in 1..=MAX_HUFFMAN_BITS {
            code = (code + u32::from(counts[bits - 1])) << 1;
            first_code[bits] = code;
            first_symbol[bits] = total;
            total += usize::from(counts[bits]);
        }

        let mut offsets = first_symbol;
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            let len_usize = usize::from(len);
            if len_usize > 0 {
                let idx = offsets[len_usize];
                if let Some(slot) = symbols.get_mut(idx) {
                    *slot = sym as u16;
                }
                offsets[len_usize] += 1;
            }
        }

        Ok(Self {
            counts,
            first_code,
            first_symbol,
            symbols,
        })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0u32;
        for bits in 1..=MAX_HUFFMAN_BITS {
            code = (code << 1) + reader.read_bit()?;
            let count = u32::from(self.counts[bits]);
            let first = self.first_code[bits];
            if code >= first && code - first < count {
                let idx = self.first_symbol[bits] + (code - first) as usize;
                return self
                    .symbols
                    .get(idx)
                    .copied()
                    .ok_or_else(|| String::from("huffman symbol index out of range"));
            }
        }
        Err(String::from("invalid huffman code"))
    }
}

fn inflate_deflate(input: &[u8]) -> Result<Vec<u8>, String> {
    inflate_deflate_with_limit(input, MAX_DECOMPRESSED_BYTES)
}

fn inflate_deflate_with_limit(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut reader = BitReader::new(input);
    let mut out = Vec::new();

    loop {
        let bfinal = reader.read_bit()?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                reader.align_byte();
                let len = reader.read_bits(16)? as u16;
                let nlen = reader.read_bits(16)? as u16;
                if len != !nlen {
                    return Err(String::from("corrupt deflate stored block length"));
                }
                if out.len().saturating_add(usize::from(len)) > max_bytes {
                    return Err(String::from("decompressed payload exceeds size limit"));
                }
                reader.read_aligned_bytes(usize::from(len), &mut out)?;
            }
            1 => {
                let mut lit_lengths = [0u8; 288];
                lit_lengths[..144].fill(8);
                lit_lengths[144..256].fill(9);
                lit_lengths[256..280].fill(7);
                lit_lengths[280..288].fill(8);
                let dist_lengths = [5u8; 32];
                let lit_table = HuffmanTable::from_lengths(&lit_lengths)?;
                let dist_table = HuffmanTable::from_lengths(&dist_lengths)?;
                decode_huffman_block(&mut reader, &lit_table, &dist_table, &mut out, max_bytes)?;
            }
            2 => {
                let (lit_table, dist_table) = read_dynamic_tables(&mut reader)?;
                decode_huffman_block(&mut reader, &lit_table, &dist_table, &mut out, max_bytes)?;
            }
            _ => return Err(String::from("invalid deflate block type")),
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

fn read_dynamic_tables(reader: &mut BitReader<'_>) -> Result<(HuffmanTable, HuffmanTable), String> {
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;

    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[CODE_LEN_ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let cl_table = HuffmanTable::from_lengths(&cl_lengths)?;

    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths
                    .last()
                    .ok_or_else(|| String::from("invalid huffman repeat code"))?;
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(String::from("huffman code length overflow"));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err(String::from("huffman zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err(String::from("huffman long zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(String::from("invalid code length symbol")),
        }
    }
    let lit_table = HuffmanTable::from_lengths(&lengths[..hlit])?;
    let dist_table = HuffmanTable::from_lengths(&lengths[hlit..])?;
    Ok((lit_table, dist_table))
}

fn decode_huffman_block(
    reader: &mut BitReader<'_>,
    lit_table: &HuffmanTable,
    dist_table: &HuffmanTable,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<(), String> {
    loop {
        let sym = lit_table.decode(reader)?;
        if sym < 256 {
            if out.len() >= max_bytes {
                return Err(String::from("decompressed payload exceeds size limit"));
            }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let len_idx = usize::from(sym - 257);
            let base_len = *LENGTH_BASE
                .get(len_idx)
                .ok_or_else(|| String::from("invalid deflate length symbol"))?;
            let extra_len = reader.read_bits(LENGTH_EXTRA[len_idx])? as usize;
            let copy_len = usize::from(base_len) + extra_len;

            let dist_sym = usize::from(dist_table.decode(reader)?);
            let base_dist = *DIST_BASE
                .get(dist_sym)
                .ok_or_else(|| String::from("invalid deflate distance symbol"))?;
            let extra_dist = reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
            let distance = usize::from(base_dist) + extra_dist;

            if distance == 0 || distance > out.len() {
                return Err(String::from("deflate back-reference out of bounds"));
            }
            if out.len().saturating_add(copy_len) > max_bytes {
                return Err(String::from("decompressed payload exceeds size limit"));
            }
            let start = out.len() - distance;
            for i in 0..copy_len {
                let byte = out[start + i];
                out.push(byte);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inflate_deflate_with_limit;

    fn push_bits(out: &mut Vec<u8>, buf: &mut u64, count: &mut u8, val: u32, bits: u8, msb: bool) {
        for i in 0..bits {
            let bit = if msb {
                (val >> (bits - 1 - i)) & 1
            } else {
                (val >> i) & 1
            };
            *buf |= u64::from(bit) << *count;
            *count += 1;
            if *count == 8 {
                out.push(*buf as u8);
                *buf = 0;
                *count = 0;
            }
        }
    }

    fn fixed_rle_a(len_sym: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let (mut buf, mut count) = (0u64, 0u8);
        push_bits(&mut out, &mut buf, &mut count, 1, 1, false);
        push_bits(&mut out, &mut buf, &mut count, 1, 2, false);
        push_bits(&mut out, &mut buf, &mut count, 0x30 + 65, 8, true);
        push_bits(&mut out, &mut buf, &mut count, len_sym - 256, 7, true);
        push_bits(&mut out, &mut buf, &mut count, 0, 1, false);
        push_bits(&mut out, &mut buf, &mut count, 0, 5, true);
        push_bits(&mut out, &mut buf, &mut count, 0, 7, true);
        if count > 0 {
            out.push(buf as u8);
        }
        out
    }

    #[test]
    fn inflate_deflate_limit_checks_stored_and_huffman_boundaries() {
        let mut stored_16 = vec![0x01, 16, 0, !16u8, 0xff];
        stored_16.extend(std::iter::repeat_n(b'a', 16));
        assert_eq!(
            inflate_deflate_with_limit(&stored_16, 16).unwrap(),
            vec![b'a'; 16]
        );

        let mut stored_18 = vec![0x01, 18, 0, !18u8, 0xff];
        stored_18.extend(std::iter::repeat_n(b'a', 18));
        assert_eq!(
            inflate_deflate_with_limit(&stored_18, 16).unwrap_err(),
            "decompressed payload exceeds size limit"
        );

        let huff_16 = fixed_rle_a(267);
        assert_eq!(
            inflate_deflate_with_limit(&huff_16, 16).unwrap(),
            vec![b'A'; 16]
        );

        let huff_18 = fixed_rle_a(268);
        assert_eq!(
            inflate_deflate_with_limit(&huff_18, 16).unwrap_err(),
            "decompressed payload exceeds size limit"
        );
    }
}
