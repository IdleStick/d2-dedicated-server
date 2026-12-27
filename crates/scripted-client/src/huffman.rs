//! Decoding of the compression of the server's game packets, which the client undoes with a
//! fixed table of code lengths.

// Code lengths and code assignment adapted from libd2 (packages/util/src/huffman.zig).
// MIT License, Copyright (c) 2026 jaenster
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software
// and associated documentation files (the "Software"), to deal in the Software without
// restriction, including without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all copies or
// substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED.

use std::sync::LazyLock;

const LONGEST: usize = 11;

#[rustfmt::skip]
const LENGTHS: [u8; 256] = [
    1, 4, 6, 7, 7, 6, 7, 7, 7, 8, 7, 8, 8, 7, 9, 8,
    8, 8, 7, 6, 6, 7, 8, 8, 8, 9, 9, 10, 10, 8, 7, 8,
    8, 10, 10, 10, 10, 9, 10, 10, 9, 10, 10, 10, 10, 10, 10, 11,
    9, 9, 10, 10, 10, 10, 10, 10, 10, 10, 10, 9, 10, 10, 10, 10,
    9, 10, 10, 9, 10, 9, 10, 10, 10, 10, 10, 10, 9, 9, 10, 11,
    9, 8, 9, 10, 11, 9, 9, 10, 9, 10, 10, 10, 11, 10, 10, 10,
    10, 10, 9, 9, 9, 10, 10, 7, 7, 7, 10, 9, 8, 7, 10, 10,
    10, 11, 10, 10, 10, 10, 10, 10, 10, 10, 10, 11, 10, 10, 10, 10,
    7, 10, 10, 10, 11, 11, 11, 11, 11, 10, 10, 11, 11, 11, 11, 10,
    9, 11, 11, 10, 11, 9, 9, 9, 10, 11, 11, 11, 11, 11, 11, 11,
    10, 11, 10, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11,
    10, 11, 11, 11, 11, 11, 11, 11, 10, 11, 11, 11, 11, 11, 11, 11,
    10, 11, 10, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 10, 11,
    11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11, 11,
    10, 11, 10, 11, 11, 11, 11, 11, 10, 11, 11, 11, 11, 11, 11, 11,
    10, 11, 11, 11, 11, 11, 11, 11, 10, 11, 11, 11, 11, 11, 11, 6,
];

/// For every code length, the symbol of each code of that length.
static SYMBOLS: LazyLock<Vec<Vec<Option<u8>>>> = LazyLock::new(|| {
    let mut symbols: Vec<Vec<Option<u8>>> =
        (0..=LONGEST).map(|bits| vec![None; 1 << bits]).collect();
    // Canonical codes, longest first: the first is 0, and each step to a shorter length drops
    // bits from the next one up.
    let mut order: Vec<u8> = (0..=u8::MAX).collect();
    order.sort_by_key(|&symbol| std::cmp::Reverse(LENGTHS[usize::from(symbol)]));
    let (mut code, mut previous) = (0_usize, LONGEST);
    for symbol in order {
        let bits = usize::from(LENGTHS[usize::from(symbol)]);
        code >>= previous - bits;
        symbols[bits][code] = Some(symbol);
        (code, previous) = (code + 1, bits);
    }
    symbols
});

/// The bytes of one block, or `None` when they would be more than `limit`. The bits left over at
/// the end, too few for a code, are padding.
pub(crate) fn decompress(block: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut code, mut bits) = (0_usize, 0_usize);
    for &byte in block {
        for shift in (0..8).rev() {
            code = code << 1 | usize::from(byte >> shift & 1);
            bits += 1;
            if let Some(&Some(symbol)) = SYMBOLS.get(bits).and_then(|level| level.get(code)) {
                if out.len() == limit {
                    return None;
                }
                out.push(symbol);
                (code, bits) = (0, 0);
            } else if bits == LONGEST {
                return None;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lengths_fill_the_code_space_and_zeros_pack_eight_to_a_byte() {
        let used: usize = LENGTHS
            .iter()
            .map(|&bits| 1 << (LONGEST - usize::from(bits)))
            .sum();
        assert_eq!(used, 1 << LONGEST);
        // Symbol 0 has the only one-bit code, which is 1.
        assert_eq!(decompress(&[0xff], 8), Some(vec![0; 8]));
        assert_eq!(decompress(&[0xff], 7), None);
    }
}
