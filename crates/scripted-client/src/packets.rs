//! Where one packet of the game server ends. The stream carries no lengths: the client knows
//! the size of each opcode, or reads it from the packet.

// Sizes and variable lengths adapted from libd2 (packages/net/src/sc.zig).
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

/// Including the opcode; 0: no such packet; -1: given by the packet itself.
#[rustfmt::skip]
const SIZES: [i16; 0xb5] = [
    1, 8, 1, 12, 1, 1, 1, 6, 6, 11, 6, 6, 9, 13, 12, 16, // 0x00
    16, 8, 26, 14, 18, 11, -1, 0, 15, 2, 2, 3, 5, 3, 4, 6, // 0x10
    10, 12, 12, 13, 90, 90, -1, 40, 103, 97, 15, 0, 8, 0, 0, 0, // 0x20
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1, 8, // 0x30
    13, 0, 6, 0, 0, 13, 0, 11, 11, 0, 0, 0, 16, 17, 7, 1, // 0x40
    15, 14, 42, 10, 3, 0, 0, 14, 7, 26, 40, -1, 5, 6, 38, 5, // 0x50
    7, 2, 7, 21, 0, 7, 7, 16, 21, 12, 12, 16, 16, 10, 1, 1, // 0x60
    1, 1, 1, 32, 10, 13, 6, 2, 21, 6, 13, 8, 6, 18, 5, 10, // 0x70
    0, 20, 29, 0, 0, 0, 0, 0, 0, 2, 6, 6, 11, 7, 10, 33, // 0x80
    13, 26, 6, 8, -1, 13, 9, 1, 7, 16, 17, 7, -1, -1, 7, 8, // 0x90
    10, 7, 8, 24, 3, 8, -1, 7, -1, 7, -1, 7, -1, 0, -1, -1, // 0xa0
    1, 0, 53, -1, 5, // 0xb0
];

/// The size of the packet that `bytes` starts with, or `None` when it is not all there or cannot
/// be a packet.
pub(crate) fn size(bytes: &[u8]) -> Option<usize> {
    let &op = bytes.first()?;
    let byte = |at: usize| bytes.get(at).map(|&b| usize::from(b));
    let word = |at: usize| Some(byte(at)? | byte(at + 1)? << 8);
    let size = match *SIZES.get(usize::from(op))? {
        -1 => match op {
            0x16 | 0x5b => word(1)?,
            // A fixed head, then a name and a text, each ending in a zero.
            0x26 => {
                const HEAD: usize = 10;
                let mut zeros = bytes
                    .iter()
                    .enumerate()
                    .skip(HEAD)
                    .filter(|&(_, &b)| b == 0);
                zeros.nth(1)?.0 + 1
            }
            0x3e => byte(1)?,
            0x94 => (byte(1)? + 2) * 3,
            0x9c | 0x9d => byte(2)?,
            0xa6 => word(2)?,
            0xa8 | 0xaa => byte(6)?,
            0xac => byte(12)?,
            0xae => word(1)? + 3,
            0xaf => match byte(1)? {
                0 => 2,
                length => length + 1,
            },
            0xb3 => byte(1)? + 7,
            _ => return None,
        },
        fixed => usize::try_from(fixed).ok()?,
    };
    (size > 0 && size <= bytes.len()).then_some(size)
}
