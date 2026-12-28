//! A small zip reader and writer, enough for `.ochre` files
//! ([ADR-0003](../../../docs/decisions/ADR-0003-dependencies-for-core-and-mcp.md)).
//!
//! The writer stores entries uncompressed: an `.ochre` file holds PNGs,
//! which are compressed already, and a small JSON description. Every entry
//! carries the same fixed date, so the same document always produces the
//! same bytes. The reader accepts stored and deflated entries, so a file
//! re-zipped by another tool still opens. No zip64, encryption or
//! multi-disk archives.
//!
//! Format: PKWARE's APPNOTE.TXT, sections 4.3 and 4.4.

use crate::Error;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_CENTRAL: u32 = 0x0605_4b50;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// Version 2.0: what stored and deflated entries need.
const VERSION: u16 = 20;
/// General purpose flag bit 11: names are UTF-8.
const UTF8_NAMES: u16 = 1 << 11;
const ENCRYPTED: u16 = 1;
/// 1 January 1980, the earliest date zip can hold, at midnight.
const DOS_DATE: u16 = (1 << 5) | 1;
const DOS_TIME: u16 = 0;
/// The largest entry the reader will unpack.
const MAX_ENTRY: u32 = 1 << 30;

fn bad(reason: impl Into<String>) -> Error {
    Error::invalid(format!("not a readable zip file: {}", reason.into()))
}

/// Builds a zip archive in memory.
#[derive(Default)]
pub struct ZipWriter {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl ZipWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an entry, stored uncompressed.
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        let too_big = || Error::invalid(format!("{name} is too large for a zip file"));
        let size = u32::try_from(data.len()).map_err(|_| too_big())?;
        let offset = u32::try_from(self.out.len()).map_err(|_| too_big())?;
        let name_len = u16::try_from(name.len()).map_err(|_| too_big())?;
        self.count = self
            .count
            .checked_add(1)
            .ok_or_else(|| Error::invalid("too many entries for a zip file"))?;
        let crc = crc32fast::hash(data);

        let out = &mut self.out;
        put32(out, LOCAL_HEADER);
        put16(out, VERSION);
        put16(out, UTF8_NAMES);
        put16(out, STORED);
        put16(out, DOS_TIME);
        put16(out, DOS_DATE);
        put32(out, crc);
        put32(out, size); // compressed
        put32(out, size); // uncompressed
        put16(out, name_len);
        put16(out, 0); // extra field
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        let c = &mut self.central;
        put32(c, CENTRAL_HEADER);
        put16(c, VERSION); // made by
        put16(c, VERSION); // needed
        put16(c, UTF8_NAMES);
        put16(c, STORED);
        put16(c, DOS_TIME);
        put16(c, DOS_DATE);
        put32(c, crc);
        put32(c, size);
        put32(c, size);
        put16(c, name_len);
        put16(c, 0); // extra field
        put16(c, 0); // comment
        put16(c, 0); // disk
        put16(c, 0); // internal attributes
        put32(c, 0); // external attributes
        put32(c, offset);
        c.extend_from_slice(name.as_bytes());
        Ok(())
    }

    /// Finishes the archive and returns its bytes.
    pub fn finish(mut self) -> Result<Vec<u8>, Error> {
        let too_big = || Error::invalid("the document is too large for a zip file");
        let central_offset = u32::try_from(self.out.len()).map_err(|_| too_big())?;
        let central_size = u32::try_from(self.central.len()).map_err(|_| too_big())?;
        self.out.extend_from_slice(&self.central);
        let out = &mut self.out;
        put32(out, END_OF_CENTRAL);
        put16(out, 0); // this disk
        put16(out, 0); // disk with the central directory
        put16(out, self.count);
        put16(out, self.count);
        put32(out, central_size);
        put32(out, central_offset);
        put16(out, 0); // comment
        Ok(self.out)
    }
}

fn put16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// One entry, as the central directory describes it.
#[derive(Clone, Debug)]
struct Entry {
    name: String,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u32,
    size: u32,
    offset: u32,
}

/// A zip archive read from bytes.
pub struct ZipArchive<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
}

impl<'a> ZipArchive<'a> {
    /// Reads the archive's directory.
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        // The end record is 22 bytes plus a comment of up to 65535 bytes.
        let earliest = data.len().saturating_sub(22 + 0xffff);
        let end = (earliest..=data.len().saturating_sub(22))
            .rev()
            .find(|&i| get32(data, i) == Some(END_OF_CENTRAL))
            .ok_or_else(|| bad("no end-of-directory record"))?;
        let count = get16(data, end + 10).ok_or_else(|| bad("short end record"))? as usize;
        let mut at = get32(data, end + 16).ok_or_else(|| bad("short end record"))? as usize;

        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let field = |offset: usize, len: usize| -> Result<u32, Error> {
                let v = if len == 2 {
                    get16(data, at + offset).map(u32::from)
                } else {
                    get32(data, at + offset)
                };
                v.ok_or_else(|| bad("the directory is cut short"))
            };
            if field(0, 4)? != CENTRAL_HEADER {
                return Err(bad("a directory entry is damaged"));
            }
            let name_len = field(28, 2)? as usize;
            let skip = field(30, 2)? as usize + field(32, 2)? as usize;
            let name_bytes = data
                .get(at + 46..at + 46 + name_len)
                .ok_or_else(|| bad("the directory is cut short"))?;
            entries.push(Entry {
                name: String::from_utf8_lossy(name_bytes).into_owned(),
                flags: field(8, 2)? as u16,
                method: field(10, 2)? as u16,
                crc: field(16, 4)?,
                compressed: field(20, 4)?,
                size: field(24, 4)?,
                offset: field(42, 4)?,
            });
            at += 46 + name_len + skip;
        }
        Ok(Self { data, entries })
    }

    /// Entry names, in archive order.
    #[cfg(test)]
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    /// An entry's contents, or `None` if there is no such entry. Checks the
    /// CRC.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let Some(e) = self.entries.iter().find(|e| e.name == name) else {
            return Ok(None);
        };
        if e.flags & ENCRYPTED != 0 {
            return Err(bad(format!("{name} is encrypted")));
        }
        if e.size > MAX_ENTRY || e.compressed > MAX_ENTRY {
            return Err(bad(format!("{name} is too large")));
        }
        let at = e.offset as usize;
        if get32(self.data, at) != Some(LOCAL_HEADER) {
            return Err(bad(format!("{name}'s header is damaged")));
        }
        let skip = get16(self.data, at + 26)
            .zip(get16(self.data, at + 28))
            .map(|(n, x)| n as usize + x as usize)
            .ok_or_else(|| bad(format!("{name} is cut short")))?;
        let start = at + 30 + skip;
        let raw = self
            .data
            .get(start..start + e.compressed as usize)
            .ok_or_else(|| bad(format!("{name} is cut short")))?;
        let bytes = match e.method {
            STORED => raw.to_vec(),
            DEFLATED => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, e.size as usize)
                .map_err(|_| bad(format!("{name} could not be decompressed")))?,
            other => {
                return Err(bad(format!(
                    "{name} uses compression method {other}, which Ochre does not read"
                )));
            }
        };
        if bytes.len() != e.size as usize || crc32fast::hash(&bytes) != e.crc {
            return Err(bad(format!(
                "{name} is damaged (its checksum does not match)"
            )));
        }
        Ok(Some(bytes))
    }
}

fn get16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn get32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive() -> Vec<u8> {
        let mut w = ZipWriter::new();
        w.add("document.json", b"{\"a\": 1}").unwrap();
        w.add("layers/0.png", &[0, 1, 2, 3, 255]).unwrap();
        w.add("empty", b"").unwrap();
        w.finish().unwrap()
    }

    #[test]
    fn round_trips() {
        let bytes = archive();
        let z = ZipArchive::parse(&bytes).unwrap();
        assert_eq!(
            z.names().collect::<Vec<_>>(),
            ["document.json", "layers/0.png", "empty"]
        );
        assert_eq!(z.read("document.json").unwrap().unwrap(), b"{\"a\": 1}");
        assert_eq!(z.read("layers/0.png").unwrap().unwrap(), [0, 1, 2, 3, 255]);
        assert_eq!(z.read("empty").unwrap().unwrap(), b"");
        assert!(z.read("missing").unwrap().is_none());
    }

    #[test]
    fn same_input_same_bytes() {
        assert_eq!(archive(), archive());
    }

    #[test]
    fn damage_is_detected() {
        let mut bytes = archive();
        // Flip a byte inside document.json's data (after its 30 + 13 byte header).
        bytes[30 + 13 + 2] ^= 0xff;
        let z = ZipArchive::parse(&bytes).unwrap();
        let err = z.read("document.json").unwrap_err();
        assert!(err.to_string().contains("checksum"), "{err}");

        assert!(ZipArchive::parse(b"definitely not a zip").is_err());
        assert!(ZipArchive::parse(&[]).is_err());
        let cut = archive();
        assert!(ZipArchive::parse(&cut[..cut.len() - 30]).is_err());
    }

    #[test]
    fn reads_deflated_entries() {
        // Build an archive by hand whose one entry is deflated, as another
        // zip tool would write it.
        let text = b"hello hello hello hello hello";
        let packed = miniz_oxide::deflate::compress_to_vec(text, 6);
        let mut w = ZipWriter::new();
        w.add("t", &packed).unwrap();
        let mut bytes = w.finish().unwrap();
        // Patch the method, CRC and uncompressed size in both headers.
        let crc = crc32fast::hash(text).to_le_bytes();
        let size = (text.len() as u32).to_le_bytes();
        let central = bytes.len() - 22 - (46 + 1);
        for (header, method_at) in [(0usize, 8usize), (central, 10)] {
            bytes[header + method_at..header + method_at + 2]
                .copy_from_slice(&DEFLATED.to_le_bytes());
            let (crc_at, size_at) = if header == 0 { (14, 22) } else { (16, 24) };
            bytes[header + crc_at..header + crc_at + 4].copy_from_slice(&crc);
            bytes[header + size_at..header + size_at + 4].copy_from_slice(&size);
        }
        let z = ZipArchive::parse(&bytes).unwrap();
        assert_eq!(z.read("t").unwrap().unwrap(), text);
    }
}
