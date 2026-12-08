//! Carry security, attributes, extended attributes and alternate data streams
//! over to a staged file.

use super::{Descriptor, Stat, from_wide_ptr, handle, real_path, reopen, stat};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::ffi::OsStringExt,
    path::Path,
};
use windows_sys::{
    Wdk::Storage::FileSystem::{NtQueryEaFile, NtQueryInformationFile, NtSetEaFile},
    Win32::{
        Foundation::{ERROR_HANDLE_EOF, ERROR_MORE_DATA, LocalFree, RtlNtStatusToDosError},
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo,
                SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR, SetKernelObjectSecurity,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_ENCRYPTED, FILE_ATTRIBUTE_HIDDEN,
            FILE_ATTRIBUTE_INTEGRITY_STREAM, FILE_ATTRIBUTE_NORMAL,
            FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_SPARSE_FILE, FILE_ATTRIBUTE_SYSTEM, FILE_ATTRIBUTE_TEMPORARY,
            FILE_BASIC_INFO, FILE_READ_ATTRIBUTES, FILE_READ_EA, FILE_STREAM_INFO,
            FILE_WRITE_ATTRIBUTES, FILE_WRITE_EA, FileBasicInfo, FileStreamInfo,
            GetFileInformationByHandleEx, READ_CONTROL, SetFileInformationByHandle, WRITE_DAC,
            WRITE_OWNER,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

/// Attributes that describe the file rather than its new contents. A saved
/// file is modified, so Windows sets its archive bit as usual.
const PRESERVED: u32 = FILE_ATTRIBUTE_READONLY
    | FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
/// Storage transforms the staged file inherits from its folder. A mismatch
/// would silently change how the saved bytes are stored.
const INHERITED: u32 = FILE_ATTRIBUTE_ENCRYPTED
    | FILE_ATTRIBUTE_COMPRESSED
    | FILE_ATTRIBUTE_SPARSE_FILE
    | FILE_ATTRIBUTE_INTEGRITY_STREAM;
const SETTABLE: u32 = PRESERVED | FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_TEMPORARY;
const STREAM_LIMIT: u64 = 64 * 1024;
/// NTFS limits the extended attributes of one file to 64 KiB.
const EA_LIMIT: usize = 64 * 1024;
const SECURITY: u32 =
    OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
const FILE_EA_INFORMATION: i32 = 7;
/// `FILE_FULL_EA_INFORMATION` up to `EaName`: offset, flags and two lengths.
const EA_HEADER: usize = 8;
const STATUS_NO_EAS_ON_FILE: i32 = 0xC000_0052_u32 as i32;
const STATUS_NO_MORE_EAS: i32 = 0x8000_0012_u32 as i32;

/// One extended attribute: flags, name and value.
type Attribute = (u8, Vec<u8>, Vec<u8>);

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "The file has an unsupported security or filesystem attribute. The draft remains unsaved.",
    )
}

fn not_preserved() -> io::Error {
    io::Error::other("The filesystem could not preserve the file metadata.")
}

fn nt_error(status: i32) -> io::Error {
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

/// `staged` is a new file opened for writing by Offish.
pub(crate) fn preserve_metadata(source: &File, staged: &File, metadata: &Stat) -> io::Result<()> {
    let current = stat(staged)?;
    if current.attributes() & INHERITED != metadata.attributes() & INHERITED {
        return Err(unsupported());
    }
    let attributes = extended_attributes(source)?;
    let wanted = streams(source)?;
    let security = descriptor_text(source)?;
    if descriptor_text(staged)? != security {
        let writable =
            reopen(staged, READ_CONTROL | WRITE_DAC | WRITE_OWNER).map_err(|_| not_preserved())?;
        let descriptor = Descriptor::parse(&security)?;
        if unsafe { SetKernelObjectSecurity(handle(&writable), SECURITY, descriptor.as_ptr()) } == 0
        {
            return Err(not_preserved());
        }
    }
    // Staged folders are opened read-only.
    let writer = reopen(staged, FILE_WRITE_ATTRIBUTES | FILE_WRITE_EA)?;
    if !attributes.is_empty() {
        set_extended_attributes(&writer, &attributes)?;
    }
    let target = real_path(staged)?;
    for (name, bytes) in &wanted {
        let mut stream = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stream_path(&target, name))?;
        stream.write_all(bytes)?;
        stream.sync_all()?;
    }
    let flags =
        (current.attributes() & SETTABLE & !PRESERVED) | (metadata.attributes() & PRESERVED);
    let mut basic: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    basic.FileAttributes = if flags == 0 {
        FILE_ATTRIBUTE_NORMAL
    } else {
        flags
    };
    if unsafe {
        SetFileInformationByHandle(
            handle(&writer),
            FileBasicInfo,
            (&raw const basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // The staged handle may write but not read extended attributes.
    let written = reopen(staged, FILE_READ_EA | FILE_READ_ATTRIBUTES | READ_CONTROL)
        .map_err(|_| not_preserved())?;
    let result = stat(&written)?;
    if result.attributes() & (PRESERVED | INHERITED)
        != metadata.attributes() & (PRESERVED | INHERITED)
        || descriptor_text(&written)? != security
        || streams(&written)? != wanted
        || extended_attributes(&written)? != attributes
    {
        return Err(not_preserved());
    }
    Ok(())
}

fn stream_path(file: &Path, name: &str) -> std::path::PathBuf {
    let mut path = file.as_os_str().to_os_string();
    path.push(name);
    path.into()
}

/// Owner, group and DACL in SDDL, including protection and inheritance flags.
/// Read and write handles both include `READ_CONTROL`.
pub(crate) fn descriptor_text(file: &File) -> io::Result<String> {
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            handle(file),
            SE_FILE_OBJECT,
            SECURITY,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let descriptor = Descriptor(descriptor);
    let mut text = std::ptr::null_mut();
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor.as_ptr(),
            SDDL_REVISION_1,
            SECURITY,
            &mut text,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let value = unsafe { from_wide_ptr(text) };
    unsafe { LocalFree(text.cast()) };
    Ok(value)
}

fn extended_attribute_size(file: &File) -> io::Result<u32> {
    let mut size = 0u32;
    let mut status_block: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    let status = unsafe {
        NtQueryInformationFile(
            handle(file),
            &mut status_block,
            (&raw mut size).cast(),
            4,
            FILE_EA_INFORMATION,
        )
    };
    if status < 0 {
        return Err(nt_error(status));
    }
    Ok(size)
}

/// Extended attributes a user program can copy, such as WSL file metadata.
/// The kernel owns `$KERNEL.` entries and refuses to set them from user mode.
pub(crate) fn extended_attributes(file: &File) -> io::Result<Vec<Attribute>> {
    if extended_attribute_size(file)? == 0 {
        return Ok(Vec::new());
    }
    let mut buffer = vec![0u32; EA_LIMIT / 4 + 64];
    let mut status_block: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    let status = unsafe {
        NtQueryEaFile(
            handle(file),
            &mut status_block,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 4) as u32,
            false,
            std::ptr::null(),
            0,
            std::ptr::null(),
            true,
        )
    };
    if status == STATUS_NO_EAS_ON_FILE || status == STATUS_NO_MORE_EAS {
        return Ok(Vec::new());
    }
    if status < 0 {
        return Err(nt_error(status));
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 4) };
    let mut result = Vec::new();
    let mut offset = 0usize;
    loop {
        if offset + EA_HEADER > bytes.len() {
            return Err(unsupported());
        }
        let next = u32::from_ne_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let flags = bytes[offset + 4];
        let name_length = bytes[offset + 5] as usize;
        let value_length = u16::from_ne_bytes([bytes[offset + 6], bytes[offset + 7]]) as usize;
        let name_start = offset + EA_HEADER;
        let value_start = name_start + name_length + 1;
        if value_start + value_length > bytes.len() {
            return Err(unsupported());
        }
        let name = bytes[name_start..name_start + name_length].to_vec();
        if !name.to_ascii_uppercase().starts_with(b"$KERNEL.") {
            result.push((
                flags,
                name,
                bytes[value_start..value_start + value_length].to_vec(),
            ));
        }
        if next == 0 {
            break;
        }
        offset += next;
    }
    result.sort();
    Ok(result)
}

pub(crate) fn set_extended_attributes(file: &File, attributes: &[Attribute]) -> io::Result<()> {
    let mut buffer = Vec::new();
    for (index, (flags, name, value)) in attributes.iter().enumerate() {
        let start = buffer.len();
        let length = EA_HEADER + name.len() + 1 + value.len();
        let padded = if index + 1 == attributes.len() {
            length
        } else {
            length.next_multiple_of(4)
        };
        buffer.resize(start + padded, 0);
        let next = if index + 1 == attributes.len() {
            0
        } else {
            padded as u32
        };
        buffer[start..start + 4].copy_from_slice(&next.to_ne_bytes());
        buffer[start + 4] = *flags;
        buffer[start + 5] = u8::try_from(name.len()).map_err(|_| unsupported())?;
        buffer[start + 6..start + 8].copy_from_slice(
            &u16::try_from(value.len())
                .map_err(|_| unsupported())?
                .to_ne_bytes(),
        );
        buffer[start + EA_HEADER..start + EA_HEADER + name.len()].copy_from_slice(name);
        let value_start = start + EA_HEADER + name.len() + 1;
        buffer[value_start..value_start + value.len()].copy_from_slice(value);
    }
    if buffer.len() > EA_LIMIT {
        return Err(unsupported());
    }
    // The kernel reads the entries as aligned structures.
    let mut aligned = vec![0u32; buffer.len().div_ceil(4)];
    unsafe {
        std::ptr::copy_nonoverlapping(buffer.as_ptr(), aligned.as_mut_ptr().cast(), buffer.len());
    }
    let mut status_block: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
    let status = unsafe {
        NtSetEaFile(
            handle(file),
            &mut status_block,
            aligned.as_ptr().cast(),
            buffer.len() as u32,
        )
    };
    if status < 0 {
        return Err(nt_error(status));
    }
    Ok(())
}

/// Named data streams such as `:Zone.Identifier:$DATA`, read in full.
pub(crate) fn streams(file: &File) -> io::Result<BTreeMap<String, Vec<u8>>> {
    let mut buffer = vec![0u64; 512];
    loop {
        if unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileStreamInfo,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
            )
        } != 0
        {
            break;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_HANDLE_EOF) => return Ok(BTreeMap::new()),
            Some(ERROR_MORE_DATA) if buffer.len() < 1 << 17 => {
                let length = buffer.len() * 2;
                buffer.resize(length, 0);
            }
            _ => return Err(error),
        }
    }
    let mut names = Vec::new();
    let base = buffer.as_ptr() as *const u8;
    let mut offset = 0usize;
    loop {
        let entry = unsafe { &*(base.add(offset) as *const FILE_STREAM_INFO) };
        let name = unsafe {
            std::slice::from_raw_parts(
                (&raw const entry.StreamName).cast::<u16>(),
                entry.StreamNameLength as usize / 2,
            )
        };
        let name = OsString::from_wide(name)
            .into_string()
            .map_err(|_| unsupported())?;
        if name != "::$DATA" {
            if !name.ends_with(":$DATA") || entry.StreamSize as u64 > STREAM_LIMIT {
                return Err(unsupported());
            }
            names.push(name);
        }
        if entry.NextEntryOffset == 0 {
            break;
        }
        offset += entry.NextEntryOffset as usize;
    }
    let path = real_path(file)?;
    let mut result = BTreeMap::new();
    for name in names {
        let mut bytes = Vec::new();
        File::open(stream_path(&path, &name))?
            .take(STREAM_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > STREAM_LIMIT {
            return Err(unsupported());
        }
        result.insert(name, bytes);
    }
    Ok(result)
}
