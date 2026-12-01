//! Resolve NetCDF dimension-scale identities using rust-hdf5's format readers.
//! The high-level attribute API cannot resolve a sequence of object references.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Mutex,
};

use rust_hdf5::{
    DatatypeMessage, H5Attribute, H5File, LinkClass,
    format::{
        BlockReader, FormatContext, FormatError, FormatResult, UNDEF_ADDR,
        checksum::checksum_metadata,
        dense_link::read_dense_links,
        global_heap::{GlobalHeapCollection, decode_vlen_reference, vlen_reference_size},
        messages::{
            MSG_FLAG_SHARED, MSG_LINK, MSG_LINK_INFO, MSG_OBJ_HEADER_CONTINUATION,
            MSG_SYMBOL_TABLE,
            continuation::ContinuationMessage,
            datatype::ReferenceKind,
            link::{LinkMessage, LinkTarget},
            link_info::LinkInfoMessage,
        },
        object_header::{OCHK_SIGNATURE, ObjectHeader, ObjectHeaderMessage},
        reference::decode_object_element,
        superblock::{SuperblockV2V3, detect_superblock_version},
    },
};

use super::{StoreError, format_error};

// The supported stores put links and dimension references in small metadata
// blocks. Refuse unusually large objects before allocating from on-disk sizes.
const MAX_METADATA_BLOCK: usize = 16 * 1024 * 1024;
const MAX_ROOT_CONTINUATIONS: usize = 64;

pub(super) struct DimensionReferences {
    source: Mutex<FileBlocks>,
    context: FormatContext,
    links: BTreeMap<String, u64>,
}

impl DimensionReferences {
    pub(super) fn open(path: &Path) -> Result<(H5File, Self), StoreError> {
        let file = File::open(path)?;
        let identity = same_file::Handle::from_file(file.try_clone()?)?;
        let mut source = FileBlocks {
            len: file.metadata()?.len(),
            file,
            base: 0,
        };
        let superblock = loop {
            let raw = source.read_block(0, 512).map_err(format_error)?;
            match detect_superblock_version(&raw) {
                Ok(2 | 3) => break SuperblockV2V3::decode(&raw).map_err(format_error)?,
                Ok(_) => return Err(schema("expected a NetCDF-4 superblock")),
                Err(FormatError::InvalidSignature) if source.base < source.len / 2 => {
                    source.base = (source.base * 2).max(512);
                }
                Err(error) => return Err(format_error(error)),
            }
        };
        if source.base != superblock.base_address {
            return Err(schema("invalid NetCDF base address"));
        }
        let context = FormatContext {
            sizeof_addr: superblock.sizeof_offsets,
            sizeof_size: superblock.sizeof_lengths,
        };
        let mut links = BTreeMap::new();
        let mut names = HashSet::new();
        let mut addresses = HashSet::new();
        let mut found_link_info = false;
        for message in root_link_messages(
            &mut source,
            &context,
            superblock.root_group_object_header_address,
        )? {
            if message.flags & MSG_FLAG_SHARED != 0 {
                return Err(schema("unsupported shared NetCDF root link metadata"));
            }
            let root_links = match message.msg_type {
                MSG_LINK => vec![
                    LinkMessage::decode(&message.data, &context)
                        .map_err(format_error)?
                        .0,
                ],
                MSG_LINK_INFO => {
                    if std::mem::replace(&mut found_link_info, true) {
                        return Err(schema("duplicate NetCDF root link information"));
                    }
                    let info = LinkInfoMessage::decode(&message.data, &context)
                        .map_err(format_error)?
                        .0;
                    read_dense_links(&info, &context, &mut source).map_err(format_error)?
                }
                _ => continue,
            };
            for link in root_links {
                if !names.insert(link.name.clone()) {
                    return Err(schema("duplicate NetCDF root link name"));
                }
                if let LinkTarget::Hard { address } = link.target {
                    if !addresses.insert(address) {
                        return Err(schema("duplicate NetCDF root link object"));
                    }
                    links.insert(link.name, address);
                }
            }
        }
        let hdf = H5File::open(path)?;
        // Workspace callers already hold a cache lease or use an immutable
        // object. Catch a concurrent replacement while opening an import.
        if identity != same_file::Handle::from_path(path)? {
            return Err(StoreError::Integrity("NetCDF changed while opening".into()));
        }
        let group = hdf.root_group();
        let listed = group.link_names()?;
        if listed.len() != names.len() {
            return Err(schema("inconsistent NetCDF root links"));
        }
        for name in listed {
            if !names.contains(&name)
                || (group.link_class(&name)? == LinkClass::Hard) != links.contains_key(&name)
            {
                return Err(schema(format!("inconsistent NetCDF root link {name}")));
            }
        }
        Ok((
            hdf,
            Self {
                source: Mutex::new(source),
                context,
                links,
            },
        ))
    }

    pub(super) fn address(&self, name: &str) -> Result<u64, StoreError> {
        self.links
            .get(name)
            .copied()
            .ok_or_else(|| schema(format!("missing local NetCDF root dataset {name}")))
    }

    pub(super) fn targets(
        &self,
        attribute: &H5Attribute,
        rank: usize,
    ) -> Result<Vec<u64>, StoreError> {
        let DatatypeMessage::VarLenSequence { base } = attribute.datatype()? else {
            return Err(schema("invalid NetCDF DIMENSION_LIST datatype"));
        };
        if !matches!(*base, DatatypeMessage::Reference { size, kind: ReferenceKind::Object1 }
            if size == u32::from(self.context.sizeof_addr))
        {
            return Err(schema("invalid NetCDF DIMENSION_LIST datatype"));
        }
        let bytes = attribute.read_raw()?;
        let width = vlen_reference_size(&self.context);
        if rank.checked_mul(width) != Some(bytes.len()) {
            return Err(schema("invalid NetCDF DIMENSION_LIST length"));
        }
        let mut source = self.source.lock().map_err(format_error)?;
        let mut heaps = HashMap::new();
        let mut targets = Vec::with_capacity(rank);
        for axis in bytes.chunks_exact(width) {
            let (count, address, index) =
                decode_vlen_reference(axis, &self.context).map_err(format_error)?;
            if count != 1 || address == 0 {
                return Err(schema("expected one NetCDF dimension scale per axis"));
            }
            let heap = match heaps.entry(address) {
                std::collections::hash_map::Entry::Occupied(heap) => heap.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let header = source.read_block(address, 32).map_err(format_error)?;
                    let size = GlobalHeapCollection::decode_size(&header, &self.context)
                        .map_err(format_error)?;
                    let bytes = source.read_block(address, size).map_err(format_error)?;
                    let (heap, _) = GlobalHeapCollection::decode(&bytes, &self.context)
                        .map_err(format_error)?;
                    entry.insert(heap)
                }
            };
            let index = u16::try_from(index).map_err(format_error)?;
            let reference = heap
                .get_object(index)
                .filter(|object| object.len() == usize::from(self.context.sizeof_addr))
                .ok_or_else(|| schema("invalid NetCDF dimension reference"))?;
            targets.push(
                decode_object_element(reference, &self.context)
                    .map_err(format_error)?
                    .ok_or_else(|| schema("empty NetCDF dimension reference"))?,
            );
        }
        Ok(targets)
    }
}

fn root_link_messages(
    source: &mut FileBlocks,
    context: &FormatContext,
    address: u64,
) -> Result<Vec<ObjectHeaderMessage>, StoreError> {
    let raw = source.read_block(address, 512).map_err(format_error)?;
    let (root, mut total_size) = match ObjectHeader::decode(&raw) {
        Err(FormatError::BufferTooShort { needed, .. }) if needed > raw.len() => {
            let raw = source.read_block(address, needed).map_err(format_error)?;
            ObjectHeader::decode(&raw)
        }
        parsed => parsed,
    }
    .map_err(format_error)?;
    let envelope_width = root.message_envelope_size();
    let mut messages = root.messages;
    let mut visited = HashSet::from([address]);
    let mut index = 0;
    while let Some(message) = messages.get(index) {
        index += 1;
        match message.msg_type {
            MSG_SYMBOL_TABLE => return Err(schema("unsupported NetCDF root symbol table")),
            MSG_OBJ_HEADER_CONTINUATION => {}
            _ => continue,
        }
        if message.flags & MSG_FLAG_SHARED != 0 {
            return Err(schema("unsupported shared NetCDF root continuation"));
        }
        let (continuation, consumed) =
            ContinuationMessage::decode(&message.data, context).map_err(format_error)?;
        if consumed != message.data.len()
            || matches!(continuation.offset, 0 | UNDEF_ADDR)
            || visited.len() > MAX_ROOT_CONTINUATIONS
            || !visited.insert(continuation.offset)
        {
            return Err(schema("invalid or excessive NetCDF root continuations"));
        }
        let length = usize::try_from(continuation.length).map_err(format_error)?;
        total_size = total_size
            .checked_add(length)
            .filter(|&size| size <= MAX_METADATA_BLOCK)
            .ok_or_else(|| schema("NetCDF root metadata is too large"))?;
        let bytes = source
            .read_block(continuation.offset, length)
            .map_err(format_error)?;
        if bytes.len() != length {
            return Err(schema("truncated NetCDF root continuation"));
        }
        read_continuation(&bytes, envelope_width, &mut messages)?;
    }
    messages.retain(|message| matches!(message.msg_type, MSG_LINK | MSG_LINK_INFO));
    Ok(messages)
}

// Frame an HDF5 v2 continuation. rust-hdf5 0.7.16 implements this framing
// internally in io/object_header_io.rs but exposes only its chunk-zero reader.
// The dependency still verifies the checksum and decodes each link message.
fn read_continuation(
    bytes: &[u8],
    envelope_width: usize,
    messages: &mut Vec<ObjectHeaderMessage>,
) -> Result<(), StoreError> {
    let (body, checksum) = bytes
        .split_last_chunk::<4>()
        .ok_or_else(|| schema("truncated NetCDF root continuation checksum"))?;
    let mut remaining = body
        .strip_prefix(&OCHK_SIGNATURE)
        .ok_or_else(|| schema("invalid NetCDF root continuation signature"))?;
    if checksum_metadata(body) != u32::from_le_bytes(*checksum) {
        return Err(schema("invalid NetCDF root continuation checksum"));
    }
    while let Some((header, payload)) = remaining.split_at_checked(envelope_width) {
        let kind = header[0];
        let length = usize::from(u16::from_le_bytes([header[1], header[2]]));
        let (data, next) = payload
            .split_at_checked(length)
            .ok_or_else(|| schema("truncated NetCDF root continuation message"))?;
        if matches!(
            kind,
            MSG_LINK | MSG_LINK_INFO | MSG_OBJ_HEADER_CONTINUATION | MSG_SYMBOL_TABLE
        ) {
            messages.push(ObjectHeaderMessage {
                msg_type: kind,
                flags: header[3],
                creation_index: 0,
                data: data.to_vec(),
            });
        }
        remaining = next;
    }
    if remaining.iter().any(|&byte| byte != 0) {
        return Err(schema("invalid NetCDF root continuation padding"));
    }
    Ok(())
}

struct FileBlocks {
    file: File,
    base: u64,
    len: u64,
}

impl BlockReader for FileBlocks {
    fn read_block(&mut self, offset: u64, length: usize) -> FormatResult<Vec<u8>> {
        let start = self
            .base
            .checked_add(offset)
            .filter(|&start| start <= self.len)
            .ok_or_else(|| FormatError::InvalidData("metadata offset outside the file".into()))?;
        let length = length.min(usize::try_from(self.len - start).unwrap_or(usize::MAX));
        if length > MAX_METADATA_BLOCK {
            return Err(FormatError::InvalidData(
                "NetCDF dimension reference metadata is too large".into(),
            ));
        }
        let mut bytes = vec![0; length];
        self.file
            .seek(SeekFrom::Start(start))
            .and_then(|_| self.file.read_exact(&mut bytes))
            .map_err(|error| FormatError::InvalidData(error.to_string()))?;
        Ok(bytes)
    }
}

fn schema(message: impl Into<String>) -> StoreError {
    StoreError::Schema(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn validates_links_in_root_continuations() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("compact.nc");
        let file = H5File::options().track_order(true).create(&path).unwrap();
        let names = [
            "first_long_coordinate_name",
            "second_long_coordinate_name",
            "third_long_coordinate_name",
        ];
        for name in names {
            file.new_dataset::<i32>().shape([2]).create(name).unwrap();
        }
        file.close().unwrap();

        let (file, references) = DimensionReferences::open(&path).unwrap();
        for name in names {
            assert!(references.address(name).is_ok());
        }
        drop((file, references));

        let mut file = File::options().read(true).write(true).open(&path).unwrap();
        let mut bytes = [0; 512];
        file.read_exact(&mut bytes).unwrap();
        let superblock = SuperblockV2V3::decode(&bytes).unwrap();
        file.seek(SeekFrom::Start(superblock.root_group_object_header_address))
            .unwrap();
        let read = file.read(&mut bytes).unwrap();
        let (root, _) = ObjectHeader::decode(&bytes[..read]).unwrap();
        let message = root
            .messages
            .iter()
            .find(|message| message.msg_type == MSG_OBJ_HEADER_CONTINUATION)
            .expect("long compact root link names spill to a continuation");
        let context = FormatContext {
            sizeof_addr: superblock.sizeof_offsets,
            sizeof_size: superblock.sizeof_lengths,
        };
        let (continuation, _) = ContinuationMessage::decode(&message.data, &context).unwrap();
        file.seek(SeekFrom::Start(
            continuation.offset + continuation.length - 1,
        ))
        .unwrap();
        let mut byte = [0];
        file.read_exact(&mut byte).unwrap();
        file.seek(SeekFrom::Current(-1)).unwrap();
        file.write_all(&[byte[0] ^ 1]).unwrap();
        drop(file);
        let Err(StoreError::Schema(message)) = DimensionReferences::open(&path) else {
            panic!("accepted an invalid continuation checksum");
        };
        assert!(message.contains("continuation checksum"), "{message}");
    }

    #[test]
    fn rejects_aliases_for_canonical_root_datasets() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("duplicate.nc");
        let file = H5File::create(&path).unwrap();
        file.new_dataset::<i32>()
            .shape([2])
            .create("first")
            .unwrap();
        file.root_group().link("alias", "first").unwrap();
        file.close().unwrap();
        let Err(StoreError::Schema(message)) = DimensionReferences::open(&path) else {
            panic!("accepted a root dataset alias");
        };
        assert!(
            message.contains("duplicate NetCDF root link object"),
            "{message}"
        );
    }
}
