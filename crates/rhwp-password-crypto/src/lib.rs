//! HWP3, HWP5, HWPX 비밀번호 보호의 공통 암호 구현.
//!
//! parser와 serializer는 컨테이너와 문서 레이아웃만 담당한다. 이 모듈은 세 형식의
//! 키 유도, 암·복호화, HWP3 raw-DEFLATE와 HWPX ODF manifest 계약을 한곳에서 소유한다.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Cursor, Read, Write};

use aes::{Aes128, Aes256};
use base64::Engine as _;
use cbc::cipher::{
    block_padding::NoPadding, Block, BlockCipherDecrypt, BlockCipherEncrypt, BlockModeDecrypt,
    BlockModeEncrypt, KeyInit, KeyIvInit,
};
use cbc::{Decryptor, Encryptor};
use crc32fast::Hasher;
use des::Des;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Decompress, FlushDecompress, Status};
use hmac::Hmac;
use pbkdf2::pbkdf2;
use quick_xml::events::Event;
use quick_xml::{Reader, Writer};
use roxmltree::{Document as XmlDocument, Node};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// 한글 7.0 이후 HWP5 비밀번호 보호의 FileHeader EncryptVersion 값.
pub const HWP5_ENCRYPT_VERSION: u32 = 4;
/// HWP3 비밀번호 암호 payload의 압축 해제 상한.
pub const MAX_HWP3_PASSWORD_DECOMPRESSED_BYTES: usize = 512 * 1024 * 1024;

const HWP3_MAGIC: &[u8; 30] = b"HWP Document File V3.00 \x1a\x01\x02\x03\x04\x05";
const HWP3_DOCUMENT_INFO_OFFSET: usize = 30;
const HWP3_FIXED_HEADER_BYTES: usize = HWP3_DOCUMENT_INFO_OFFSET + 128 + 1008;
const HWP3_PASSWORD_FLAG_OFFSET: usize = HWP3_DOCUMENT_INFO_OFFSET + 96;
const HWP3_COMPRESSION_FLAG_OFFSET: usize = HWP3_DOCUMENT_INFO_OFFSET + 124;
const HWP3_INFO_BLOCK_LENGTH_OFFSET: usize = HWP3_DOCUMENT_INFO_OFFSET + 126;
const HWP3_PASSWORD_PREFIX_BYTES: usize = 256;

const HWPX_MANIFEST_PATH: &str = "META-INF/manifest.xml";
const HWPX_PREVIEW_IMAGE_PATH: &str = "Preview/PrvImage.png";
const HWPX_AES_256_CBC: &str = "http://www.w3.org/2001/04/xmlenc#aes256-cbc";
const HWPX_SHA_256_START_KEY: &str = "http://www.w3.org/2000/09/xmldsig#sha256";
const HWPX_SHA_256_1K_SUFFIX: &str = "#sha256-1k";
const HWPX_PBKDF2_NAME: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0#pbkdf2";
const HWPX_MAX_PBKDF2_ITERATIONS: u32 = 1_000_000;
const HWPX_MAX_XML_SIZE: usize = 256 * 1024 * 1024;
const HWPX_MAX_BINDATA_SIZE: usize = 512 * 1024 * 1024;
// Bound XML inflation in the password prepass before the parser gets a reader.
const HWPX_TOTAL_XML_READ_BYTES: usize = 512 * 1024 * 1024;

type HmacSha1 = Hmac<Sha1>;
type HmacSha256 = Hmac<Sha256>;

/// 공통 암호 계층의 오류.
///
/// parser는 이 오류를 기존 형식별 오류로 변환한다. 암호나 파생 키는 오류에 포함하지 않는다.
#[derive(Debug)]
pub enum PasswordCryptoError {
    InvalidHwp3(&'static str),
    Hwp3PasswordEncoding,
    Hwp3UnsupportedUncompressed,
    DecompressedLimitExceeded { max_bytes: usize },
    WrongPasswordOrCorruptPayload,
    HwpxUnsupported(String),
    HwpxZip(String),
    HwpxXml(String),
    HwpxMissingEntry(String),
    HwpxEntryLimitExceeded { path: String, max_bytes: usize },
    HwpxXmlReadBudgetExceeded { path: String, max_bytes: usize },
    Random(String),
}

impl std::fmt::Display for PasswordCryptoError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidHwp3(message) => write!(formatter, "잘못된 HWP3 암호 문서: {message}"),
            Self::Hwp3PasswordEncoding => {
                write!(formatter, "HWP3 비밀번호는 UTF-8 텍스트여야 합니다")
            }
            Self::Hwp3UnsupportedUncompressed => write!(
                formatter,
                "지원하지 않는 HWP3 암호화 방식: 압축되지 않은 암호 본문"
            ),
            Self::DecompressedLimitExceeded { max_bytes } => write!(
                formatter,
                "비밀번호 암호문의 압축 해제 결과가 {max_bytes} 바이트 상한을 초과했습니다"
            ),
            Self::WrongPasswordOrCorruptPayload => write!(
                formatter,
                "비밀번호가 일치하지 않거나 암호화 데이터가 손상되었습니다"
            ),
            Self::HwpxUnsupported(message) => {
                write!(formatter, "지원하지 않는 HWPX 암호화: {message}")
            }
            Self::HwpxZip(message) => write!(formatter, "HWPX ZIP 오류: {message}"),
            Self::HwpxXml(message) => write!(formatter, "HWPX XML 오류: {message}"),
            Self::HwpxMissingEntry(path) => write!(formatter, "HWPX 항목이 없습니다: {path}"),
            Self::HwpxEntryLimitExceeded { path, max_bytes } => {
                write!(
                    formatter,
                    "{path}의 복호화 결과가 {max_bytes} 바이트 상한을 초과했습니다"
                )
            }
            Self::HwpxXmlReadBudgetExceeded { path, max_bytes } => write!(
                formatter,
                "HWPX XML read budget ({max_bytes} bytes) exceeded at '{path}'"
            ),
            Self::Random(message) => write!(formatter, "안전한 난수 생성 실패: {message}"),
        }
    }
}

impl std::error::Error for PasswordCryptoError {}

/// HWP5 비밀번호에서 AES-128 키를 유도한다.
fn derive_hwp5_key(password: &[u8]) -> [u8; 16] {
    let mut input = vec![0_u8; password.len() * 2];
    for (index, &byte) in password.iter().enumerate() {
        let previous = if index == 0 {
            0xec
        } else {
            password[index - 1]
        };
        input[index * 2] = previous.rotate_left(1);
        input[index * 2 + 1] = byte;
    }
    let digest = Sha1::digest(input);
    let mut key = [0_u8; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

fn hwp5_padded(data: &[u8]) -> Vec<u8> {
    let remainder = data.len() % 16;
    if remainder == 0 {
        return data.to_vec();
    }
    let mut output = data.to_vec();
    output.resize(data.len() + 16 - remainder, (16 - remainder) as u8);
    output
}

fn hwp5_shift_register(register: &mut [u8; 16], feedback_bit: u8) {
    for index in 0..15 {
        register[index] = (register[index] << 1) | (register[index + 1] >> 7);
    }
    register[15] = (register[15] << 1) | (feedback_bit & 1);
}

fn aes_msb(cipher: &Aes128, register: &[u8; 16]) -> u8 {
    let mut block = Block::<Aes128>::from(*register);
    cipher.encrypt_block(&mut block);
    block[0] >> 7
}

// [lily] 한컴이 만든 EncryptVersion 4 스트림의 꼬리(trailer).
//
// `samples/hwp3-sample16-hwp5-2024-password-123456.hwp`(한컴 2024 저장)의 암호
// 스트림 11개(DocInfo, BodyText/Section0, BinData 7개, Scripts 2개)를 모두 풀어 보면
// 같은 꼴이다.
//
//   암호문(AES bit-CFB, 스트림마다 레지스터 0에서 시작) =
//     payload(raw-DEFLATE) + 0 채움(16바이트 경계까지, 맞으면 0바이트)
//     + [CRC32(압축 푼 평문) u32 LE + 0 x12]
//     + [압축 푼 평문 길이 u32 LE + 0 x12]
//   그 뒤 평문 8바이트 = [표식 0x59CEA438 u32 LE][CRC32(위 암호문 구간의 평문) u32 LE]
//
// 한컴은 이 꼬리로 비밀번호를 확인하는 것으로 보인다. 꼬리가 없는 스트림(이 포크의
// 예전 출력)은 rhwp는 열지만 한컴 뷰어는 "암호가 맞지 않음"으로 거절했다.
// 표식 값은 위 fixture 하나에서 관측한 상수다. 비밀번호·키·스트림 이름으로 만든 후보
// 1천여 개(CRC32/Adler/MD5/SHA-1/SHA-256/AES)와 맞지 않아 형식 상수로 본다.
const HWP5_TRAILER_MAGIC: u32 = 0x59CE_A438;
const HWP5_TRAILER_CHECK_BYTES: usize = 32;
const HWP5_TRAILER_TAIL_BYTES: usize = 8;

/// 한컴 EncryptVersion 4 스트림 꼬리에서 읽은 값(테스트·진단용).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hwp5StreamTrailer {
    /// 꼬리 앞 payload + 0 채움 길이(16의 배수).
    pub padded_payload_len: usize,
    /// 압축 푼 평문의 CRC32.
    pub plain_crc32: u32,
    /// 압축 푼 평문 길이.
    pub plain_size: u32,
}

/// HWP5 EncryptVersion 4 stream을 복호화한다.
///
/// 한컴 꼬리가 있으면(표식과 CRC가 맞으면) 꼬리를 떼고 payload + 0 채움만 돌려준다.
/// 꼬리가 없는 옛 rhwp 출력은 예전처럼 전체를 복호화한다.
pub fn decrypt_hwp5_stream(ciphertext: &[u8], password: &[u8]) -> Vec<u8> {
    if let Some((mut body, trailer)) = split_hwp5_trailer(ciphertext, password) {
        body.truncate(trailer.padded_payload_len);
        return body;
    }
    hwp5_transform(ciphertext, password, false)
}

/// 한컴 꼬리를 검사해 값을 돌려준다. 꼬리가 없거나 비밀번호가 틀리면 `None`.
pub fn inspect_hwp5_stream_trailer(
    ciphertext: &[u8],
    password: &[u8],
) -> Option<Hwp5StreamTrailer> {
    split_hwp5_trailer(ciphertext, password).map(|(_, trailer)| trailer)
}

fn split_hwp5_trailer(ciphertext: &[u8], password: &[u8]) -> Option<(Vec<u8>, Hwp5StreamTrailer)> {
    let len = ciphertext.len();
    if len < HWP5_TRAILER_CHECK_BYTES + HWP5_TRAILER_TAIL_BYTES
        || !(len - HWP5_TRAILER_TAIL_BYTES).is_multiple_of(16)
    {
        return None;
    }
    let body_len = len - HWP5_TRAILER_TAIL_BYTES;
    let tail = &ciphertext[body_len..];
    let magic = u32::from_le_bytes(tail[..4].try_into().ok()?);
    let body_crc = u32::from_le_bytes(tail[4..].try_into().ok()?);
    if magic != HWP5_TRAILER_MAGIC {
        return None;
    }
    let body = hwp5_transform(&ciphertext[..body_len], password, false);
    if crc32fast::hash(&body) != body_crc {
        return None;
    }
    let check = &body[body_len - HWP5_TRAILER_CHECK_BYTES..];
    let plain_crc32 = u32::from_le_bytes(check[..4].try_into().ok()?);
    let plain_size = u32::from_le_bytes(check[16..20].try_into().ok()?);
    Some((
        body,
        Hwp5StreamTrailer {
            padded_payload_len: body_len - HWP5_TRAILER_CHECK_BYTES,
            plain_crc32,
            plain_size,
        },
    ))
}

/// HWP5 EncryptVersion 4 stream을 한컴과 같은 꼴(꼬리 포함)로 암호화한다.
///
/// `payload`는 CFB에 쓰일 스트림 바이트(압축 문서면 raw-DEFLATE)다. 꼬리의 CRC32·길이는
/// 압축을 푼 평문 기준이므로 `compressed`면 payload를 풀어서 센다(풀리지 않으면 payload
/// 자체로 센다).
pub fn encrypt_hwp5_stream(payload: &[u8], compressed: bool, password: &[u8]) -> Vec<u8> {
    let (plain_crc32, plain_size) = hwp5_plain_check(payload, compressed);
    let padded_len = payload.len().div_ceil(16) * 16;
    let mut body = Vec::with_capacity(padded_len + HWP5_TRAILER_CHECK_BYTES);
    body.extend_from_slice(payload);
    body.resize(padded_len, 0);
    let mut check = [0_u8; HWP5_TRAILER_CHECK_BYTES];
    check[..4].copy_from_slice(&plain_crc32.to_le_bytes());
    check[16..20].copy_from_slice(&plain_size.to_le_bytes());
    body.extend_from_slice(&check);
    let body_crc = crc32fast::hash(&body);
    let mut output = hwp5_transform(&body, password, true);
    output.extend_from_slice(&HWP5_TRAILER_MAGIC.to_le_bytes());
    output.extend_from_slice(&body_crc.to_le_bytes());
    output
}

fn hwp5_plain_check(payload: &[u8], compressed: bool) -> (u32, u32) {
    if compressed {
        let mut decoder = DeflateDecoder::new(payload);
        let mut hasher = Hasher::new();
        let mut total = 0_u64;
        let mut chunk = [0_u8; 64 * 1024];
        let complete = loop {
            match decoder.read(&mut chunk) {
                Ok(0) => break true,
                Ok(read) => {
                    hasher.update(&chunk[..read]);
                    total += read as u64;
                }
                Err(_) => break false,
            }
        };
        if complete && !payload.is_empty() {
            return (hasher.finalize(), total as u32);
        }
    }
    (crc32fast::hash(payload), payload.len() as u32)
}

// [lily] 한컴 암호 HWP5 의 DocInfo 첫 레코드(HWPTAG_DOCUMENT_PROPERTIES, tag 16)는
// 평문 문서의 26바이트 앞에 256바이트가 더 붙은 282바이트다(fixture
// `hwp3-sample16-hwp5-2024-password-123456.hwp`). 이 256바이트는 배포용 문서와 같은
// MSVC rand LCG 띠(키 = rand & 0xff, 길이 = (rand & 0x0f) + 1)를 그대로 늘어놓은
// 것으로, fixture 값은 시드 `0x??673C44` 로 256바이트 전부 재현된다(다른 내용은 없다).
// 한컴은 암호 문서면 이 256바이트를 건너뛰고 문서 속성을 읽는다. 앞붙이가 없던 예전
// 출력은 한컴에서 암호는 풀렸지만 구역 수 등을 엉뚱한 자리에서 읽어 본문이 비었다.
const HWP5_DOC_PROPERTIES_TAG: u32 = 16;
const HWP5_DOC_PROPERTIES_PREFIX_BYTES: usize = 256;
const HWP5_DOC_PROPERTIES_MIN_BYTES: usize = 26;

/// 한컴 암호 HWP5 문서 속성 앞붙이(256바이트 LCG 띠)를 시드로 만든다.
pub fn hwp5_doc_properties_prefix(seed: u32) -> [u8; HWP5_DOC_PROPERTIES_PREFIX_BYTES] {
    let mut state = seed;
    let mut rand = || {
        state = state.wrapping_mul(214_013).wrapping_add(2_531_011);
        (state >> 16) & 0x7fff
    };
    let mut output = [0_u8; HWP5_DOC_PROPERTIES_PREFIX_BYTES];
    let (mut remaining, mut key) = (0_u32, 0_u8);
    for byte in output.iter_mut() {
        if remaining == 0 {
            key = rand() as u8;
            remaining = (rand() & 0x0f) + 1;
        }
        *byte = key;
        remaining -= 1;
    }
    output
}

fn hwp5_first_record(doc_info: &[u8]) -> Option<(u32, usize, usize)> {
    let header = u32::from_le_bytes(doc_info.get(..4)?.try_into().ok()?);
    let size = (header >> 20) as usize;
    if size == 0xfff {
        let size = u32::from_le_bytes(doc_info.get(4..8)?.try_into().ok()?) as usize;
        return Some((header, 8, size));
    }
    Some((header, 4, size))
}

fn hwp5_rebuild_first_record(doc_info: &[u8], header: u32, body: &[u8], rest_at: usize) -> Vec<u8> {
    let tag_level = header & 0x000f_ffff;
    let mut output = Vec::with_capacity(doc_info.len() + body.len());
    if body.len() >= 0xfff {
        output.extend_from_slice(&(tag_level | (0xfff << 20)).to_le_bytes());
        output.extend_from_slice(&(body.len() as u32).to_le_bytes());
    } else {
        output.extend_from_slice(&(tag_level | ((body.len() as u32) << 20)).to_le_bytes());
    }
    output.extend_from_slice(body);
    output.extend_from_slice(&doc_info[rest_at..]);
    output
}

/// 평문 DocInfo 레코드열의 문서 속성 앞에 한컴 암호 문서 앞붙이를 넣는다.
/// 첫 레코드가 문서 속성이 아니면 그대로 돌려준다.
pub fn add_hwp5_password_doc_properties_prefix(
    doc_info: &[u8],
) -> Result<Vec<u8>, PasswordCryptoError> {
    let Some((header, offset, size)) = hwp5_first_record(doc_info) else {
        return Ok(doc_info.to_vec());
    };
    if header & 0x3ff != HWP5_DOC_PROPERTIES_TAG || doc_info.len() < offset + size {
        return Ok(doc_info.to_vec());
    }
    let mut seed = [0_u8; 4];
    getrandom::fill(&mut seed).map_err(|error| PasswordCryptoError::Random(error.to_string()))?;
    let mut body = hwp5_doc_properties_prefix(u32::from_le_bytes(seed)).to_vec();
    body.extend_from_slice(&doc_info[offset..offset + size]);
    Ok(hwp5_rebuild_first_record(
        doc_info,
        header,
        &body,
        offset + size,
    ))
}

/// 한컴 암호 HWP5 DocInfo 의 문서 속성 앞붙이를 뗀다. 앞붙이가 없으면 `None`.
pub fn strip_hwp5_password_doc_properties_prefix(doc_info: &[u8]) -> Option<Vec<u8>> {
    let (header, offset, size) = hwp5_first_record(doc_info)?;
    if header & 0x3ff != HWP5_DOC_PROPERTIES_TAG
        || size < HWP5_DOC_PROPERTIES_PREFIX_BYTES + HWP5_DOC_PROPERTIES_MIN_BYTES
        || doc_info.len() < offset + size
    {
        return None;
    }
    let body = &doc_info[offset + HWP5_DOC_PROPERTIES_PREFIX_BYTES..offset + size];
    Some(hwp5_rebuild_first_record(
        doc_info,
        header,
        body,
        offset + size,
    ))
}

/// 꼬리 없이 bit-CFB만 적용한다(옛 rhwp 출력·외부 벡터 시험용).
pub fn encrypt_hwp5_stream_raw(plaintext: &[u8], password: &[u8]) -> Vec<u8> {
    hwp5_transform(plaintext, password, true)
}

fn hwp5_transform(input: &[u8], password: &[u8], encrypt: bool) -> Vec<u8> {
    let cipher = Aes128::new_from_slice(&derive_hwp5_key(password)).expect("AES-128 key size");
    let padded = hwp5_padded(input);
    let mut register = [0_u8; 16];
    let mut output = Vec::with_capacity(input.len());

    for block in padded.chunks_exact(16) {
        let mut transformed = [0_u8; 16];
        for bit_index in 0..128 {
            let byte_index = bit_index / 8;
            let bit_offset = bit_index % 8;
            let input_bit = (block[byte_index] >> (7 - bit_offset)) & 1;
            let result_bit = input_bit ^ aes_msb(&cipher, &register);
            let feedback_bit = if encrypt { result_bit } else { input_bit };
            hwp5_shift_register(&mut register, feedback_bit);
            transformed[byte_index] |= result_bit << (7 - bit_offset);
        }
        output.extend_from_slice(&transformed);
    }
    output.truncate(input.len());
    output
}

#[derive(Clone, Copy)]
struct Hwp3Layout {
    payload_offset: usize,
    compressed: bool,
}

fn hwp3_read_u16(input: &[u8], offset: usize) -> Result<u16, PasswordCryptoError> {
    let bytes = input
        .get(offset..offset + 2)
        .ok_or(PasswordCryptoError::InvalidHwp3("문서 정보가 잘렸습니다"))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn parse_hwp3_layout(
    input: &[u8],
    password_required: bool,
) -> Result<Hwp3Layout, PasswordCryptoError> {
    if input.len() < HWP3_FIXED_HEADER_BYTES {
        return Err(PasswordCryptoError::InvalidHwp3("헤더가 너무 짧습니다"));
    }
    if input.get(..HWP3_MAGIC.len()) != Some(HWP3_MAGIC) {
        return Err(PasswordCryptoError::InvalidHwp3(
            "HWP3 시그니처가 일치하지 않습니다",
        ));
    }
    let password_flag = hwp3_read_u16(input, HWP3_PASSWORD_FLAG_OFFSET)?;
    if password_required && password_flag == 0 {
        return Err(PasswordCryptoError::InvalidHwp3(
            "암호 플래그가 설정되지 않았습니다",
        ));
    }
    if !password_required && password_flag != 0 {
        return Err(PasswordCryptoError::InvalidHwp3(
            "이미 암호 플래그가 설정되어 있습니다",
        ));
    }

    let info_block_length = usize::from(hwp3_read_u16(input, HWP3_INFO_BLOCK_LENGTH_OFFSET)?);
    let payload_offset = HWP3_FIXED_HEADER_BYTES
        .checked_add(info_block_length)
        .ok_or(PasswordCryptoError::InvalidHwp3(
            "정보 블록 길이가 넘칩니다",
        ))?;
    if payload_offset >= input.len() {
        return Err(PasswordCryptoError::InvalidHwp3("암호 본문이 없습니다"));
    }
    if password_required && !(input.len() - payload_offset).is_multiple_of(8) {
        return Err(PasswordCryptoError::InvalidHwp3(
            "암호 본문이 DES 블록 경계에 맞지 않습니다",
        ));
    }

    Ok(Hwp3Layout {
        payload_offset,
        compressed: input[HWP3_COMPRESSION_FLAG_OFFSET] != 0,
    })
}

/// 입력이 HWP3 비밀번호 암호 문서인지 확인한다.
pub fn is_hwp3_password_protected(input: &[u8]) -> Result<bool, PasswordCryptoError> {
    if input.len() < HWP3_PASSWORD_FLAG_OFFSET + 2 {
        return Err(PasswordCryptoError::InvalidHwp3(
            "문서 정보가 너무 짧습니다",
        ));
    }
    Ok(hwp3_read_u16(input, HWP3_PASSWORD_FLAG_OFFSET)? != 0)
}

/// HWP3의 UTF-16LE 비밀번호→DES 키 유도를 재현한다.
pub fn derive_hwp3_legacy_des_key(password: &str) -> [u8; 8] {
    let mut rolling = [0_u8; 7];
    for (index, byte) in password
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .enumerate()
    {
        let slot = index % rolling.len();
        rolling[slot] = (rolling[slot] ^ byte).rotate_left(1);
    }
    let mut key = [0_u8; 8];
    for bit_index in 0..56 {
        let source = rolling[bit_index / 8];
        let source_bit = (source >> (7 - (bit_index % 8))) & 1;
        key[bit_index / 7] |= source_bit << (7 - (bit_index % 7));
    }
    key
}

fn hwp3_des_ecb(payload: &mut [u8], key: &[u8; 8], encrypt: bool) {
    let cipher = Des::new_from_slice(key).expect("DES key size");
    for block in payload.chunks_exact_mut(8) {
        let block: &mut [u8; 8] = block.try_into().expect("HWP3 DES block size");
        let block: &mut Block<Des> = block.into();
        if encrypt {
            cipher.encrypt_block(block);
        } else {
            cipher.decrypt_block(block);
        }
    }
}

fn inflate_hwp3_raw_deflate(
    payload: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, PasswordCryptoError> {
    let mut decoder = Decompress::new(false);
    let mut checksum = Hasher::new();
    let mut chunk = [0_u8; 64 * 1024];
    let mut input_offset = 0_usize;
    let mut output = Vec::new();

    loop {
        let input_before = decoder.total_in();
        let output_before = decoder.total_out();
        let status = decoder
            .decompress(&payload[input_offset..], &mut chunk, FlushDecompress::None)
            .map_err(|_| PasswordCryptoError::WrongPasswordOrCorruptPayload)?;
        let consumed = usize::try_from(decoder.total_in())
            .map_err(|_| PasswordCryptoError::WrongPasswordOrCorruptPayload)?;
        let produced = usize::try_from(decoder.total_out() - output_before)
            .map_err(|_| PasswordCryptoError::WrongPasswordOrCorruptPayload)?;
        if consumed > payload.len() {
            return Err(PasswordCryptoError::WrongPasswordOrCorruptPayload);
        }
        let output_len = output
            .len()
            .checked_add(produced)
            .ok_or(PasswordCryptoError::DecompressedLimitExceeded { max_bytes })?;
        if output_len > max_bytes {
            return Err(PasswordCryptoError::DecompressedLimitExceeded { max_bytes });
        }
        checksum.update(&chunk[..produced]);
        output.extend_from_slice(&chunk[..produced]);

        if status == Status::StreamEnd {
            let trailer_end = consumed
                .checked_add(8)
                .ok_or(PasswordCryptoError::WrongPasswordOrCorruptPayload)?;
            let trailer = payload
                .get(consumed..trailer_end)
                .ok_or(PasswordCryptoError::WrongPasswordOrCorruptPayload)?;
            let expected_checksum = u32::from_le_bytes(
                trailer[..4]
                    .try_into()
                    .map_err(|_| PasswordCryptoError::WrongPasswordOrCorruptPayload)?,
            );
            let expected_size = u32::from_le_bytes(
                trailer[4..]
                    .try_into()
                    .map_err(|_| PasswordCryptoError::WrongPasswordOrCorruptPayload)?,
            );
            if output.is_empty()
                || u32::try_from(output.len())
                    .ok()
                    .filter(|size| *size == expected_size)
                    .is_none()
                || checksum.finalize() != expected_checksum
            {
                return Err(PasswordCryptoError::WrongPasswordOrCorruptPayload);
            }
            return Ok(output);
        }
        if status != Status::Ok
            || (decoder.total_in() == input_before && decoder.total_out() == output_before)
        {
            return Err(PasswordCryptoError::WrongPasswordOrCorruptPayload);
        }
        input_offset = consumed;
    }
}

/// HWP3 DES-ECB password document를 압축하지 않은 평문 HWP3로 바꾼다.
pub fn decrypt_hwp3_password_document(
    input: &[u8],
    password: &[u8],
) -> Result<Vec<u8>, PasswordCryptoError> {
    let layout = parse_hwp3_layout(input, true)?;
    if !layout.compressed {
        return Err(PasswordCryptoError::Hwp3UnsupportedUncompressed);
    }
    let password =
        std::str::from_utf8(password).map_err(|_| PasswordCryptoError::Hwp3PasswordEncoding)?;
    let mut payload = input[layout.payload_offset..].to_vec();
    hwp3_des_ecb(&mut payload, &derive_hwp3_legacy_des_key(password), false);
    let mut plain = inflate_hwp3_raw_deflate(&payload, MAX_HWP3_PASSWORD_DECOMPRESSED_BYTES)?;
    if plain.len() <= HWP3_PASSWORD_PREFIX_BYTES {
        return Err(PasswordCryptoError::InvalidHwp3(
            "HWP3 암호 확인 블록 뒤에 본문이 없습니다",
        ));
    }
    let body = plain.split_off(HWP3_PASSWORD_PREFIX_BYTES);
    let mut output = input[..layout.payload_offset].to_vec();
    output.extend_from_slice(&body);
    output[HWP3_PASSWORD_FLAG_OFFSET..HWP3_PASSWORD_FLAG_OFFSET + 2]
        .copy_from_slice(&0_u16.to_le_bytes());
    output[HWP3_COMPRESSION_FLAG_OFFSET] = 0;
    Ok(output)
}

/// 압축되지 않은 HWP3를 legacy DES-ECB password document로 만든다.
///
/// HWP3의 256-byte password confirmation 영역은 format header가 아니라 암호화 payload의
/// 일부다. 새 문서는 0으로 초기화한 영역을 사용하고, 기존 보호 문서의 암호 변경은 먼저
/// 복호화한 뒤 이 함수를 호출한다.
pub fn encrypt_hwp3_password_document(
    input: &[u8],
    password: &[u8],
) -> Result<Vec<u8>, PasswordCryptoError> {
    let layout = parse_hwp3_layout(input, false)?;
    if layout.compressed {
        return Err(PasswordCryptoError::Hwp3UnsupportedUncompressed);
    }
    let password =
        std::str::from_utf8(password).map_err(|_| PasswordCryptoError::Hwp3PasswordEncoding)?;
    let mut plain = vec![0_u8; HWP3_PASSWORD_PREFIX_BYTES];
    plain.extend_from_slice(&input[layout.payload_offset..]);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&plain)
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    let mut payload = encoder
        .finish()
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    payload.extend_from_slice(&crc32fast::hash(&plain).to_le_bytes());
    payload.extend_from_slice(
        &u32::try_from(plain.len())
            .map_err(|_| PasswordCryptoError::DecompressedLimitExceeded {
                max_bytes: u32::MAX as usize,
            })?
            .to_le_bytes(),
    );
    payload.resize((payload.len() + 7) & !7, 0);
    hwp3_des_ecb(&mut payload, &derive_hwp3_legacy_des_key(password), true);

    let mut output = input[..layout.payload_offset].to_vec();
    output[HWP3_PASSWORD_FLAG_OFFSET..HWP3_PASSWORD_FLAG_OFFSET + 2]
        .copy_from_slice(&2_u16.to_le_bytes());
    output[HWP3_COMPRESSION_FLAG_OFFSET] = 1;
    output.extend_from_slice(&payload);
    Ok(output)
}

#[derive(Clone, Copy)]
enum HwpxPbkdf2Prf {
    HmacSha1,
    HmacSha256,
}

#[derive(Debug)]
struct HwpxEntryCrypto {
    path: String,
    checksum: Vec<u8>,
    iv: Vec<u8>,
    salt: Vec<u8>,
    iterations: u32,
    key_size: usize,
}

fn hwpx_attribute(node: Node<'_, '_>, local: &str) -> Option<String> {
    node.attributes()
        .find(|attribute| attribute.name().rsplit(':').next() == Some(local))
        .map(|attribute| attribute.value().to_string())
}

fn hwpx_child<'a, 'input>(node: Node<'a, 'input>, local: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|candidate| candidate.is_element() && candidate.tag_name().name() == local)
}

fn hwpx_base64(value: Option<String>, field: &str) -> Result<Vec<u8>, PasswordCryptoError> {
    let value = value.ok_or_else(|| {
        PasswordCryptoError::HwpxUnsupported(format!("manifest {field} 값이 없습니다"))
    })?;
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .map_err(|_| {
            PasswordCryptoError::HwpxUnsupported(format!("manifest {field} 값이 base64가 아닙니다"))
        })
}

fn parse_hwpx_manifest(data: &[u8]) -> Result<Vec<HwpxEntryCrypto>, PasswordCryptoError> {
    let text = std::str::from_utf8(data).map_err(|_| {
        PasswordCryptoError::HwpxUnsupported("manifest.xml이 UTF-8이 아닙니다".to_string())
    })?;
    let document = XmlDocument::parse(text).map_err(|_| {
        PasswordCryptoError::HwpxUnsupported("manifest.xml 파싱에 실패했습니다".to_string())
    })?;
    let mut entries = Vec::new();
    let mut paths = HashSet::new();

    for file_entry in document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "file-entry")
    {
        let Some(encryption) = hwpx_child(file_entry, "encryption-data") else {
            continue;
        };
        let algorithm = hwpx_child(encryption, "algorithm").ok_or_else(|| {
            PasswordCryptoError::HwpxUnsupported(
                "manifest 암호 알고리즘 정보가 없습니다".to_string(),
            )
        })?;
        let derivation = hwpx_child(encryption, "key-derivation").ok_or_else(|| {
            PasswordCryptoError::HwpxUnsupported("manifest 키 파생 정보가 없습니다".to_string())
        })?;
        let start_key = hwpx_child(encryption, "start-key-generation").ok_or_else(|| {
            PasswordCryptoError::HwpxUnsupported("manifest 시작 키 정보가 없습니다".to_string())
        })?;
        let path = hwpx_attribute(file_entry, "full-path").ok_or_else(|| {
            PasswordCryptoError::HwpxUnsupported("manifest 암호화 경로가 없습니다".to_string())
        })?;
        if path.is_empty() || !paths.insert(path.clone()) {
            return Err(PasswordCryptoError::HwpxUnsupported(
                "manifest 암호화 경로가 비어 있거나 중복됩니다".to_string(),
            ));
        }
        let iterations = hwpx_attribute(derivation, "iteration-count")
            .ok_or_else(|| {
                PasswordCryptoError::HwpxUnsupported("manifest 반복 횟수가 없습니다".to_string())
            })?
            .parse::<u32>()
            .map_err(|_| {
                PasswordCryptoError::HwpxUnsupported(
                    "manifest 반복 횟수가 올바르지 않습니다".to_string(),
                )
            })?;
        let key_size = hwpx_attribute(derivation, "key-size")
            .ok_or_else(|| {
                PasswordCryptoError::HwpxUnsupported("manifest 키 크기가 없습니다".to_string())
            })?
            .parse::<usize>()
            .map_err(|_| {
                PasswordCryptoError::HwpxUnsupported(
                    "manifest 키 크기가 올바르지 않습니다".to_string(),
                )
            })?;
        let checksum_type = hwpx_attribute(encryption, "checksum-type").unwrap_or_default();
        let algorithm_name = hwpx_attribute(algorithm, "algorithm-name").unwrap_or_default();
        let start_key_algorithm =
            hwpx_attribute(start_key, "start-key-generation-name").unwrap_or_default();
        let checksum = hwpx_base64(hwpx_attribute(encryption, "checksum"), "checksum")?;
        let iv = hwpx_base64(
            hwpx_attribute(algorithm, "initialisation-vector"),
            "initialisation-vector",
        )?;
        let salt = hwpx_base64(hwpx_attribute(derivation, "salt"), "salt")?;

        if algorithm_name != HWPX_AES_256_CBC
            || key_size != 32
            || iv.len() != 16
            || salt.is_empty()
            || iterations == 0
            || iterations > HWPX_MAX_PBKDF2_ITERATIONS
            || start_key_algorithm != HWPX_SHA_256_START_KEY
            || !checksum_type.ends_with(HWPX_SHA_256_1K_SUFFIX)
            || checksum.len() != 32
        {
            return Err(PasswordCryptoError::HwpxUnsupported(
                "AES-256-CBC / SHA-256 / PBKDF2 ODF 계약과 다릅니다".to_string(),
            ));
        }
        entries.push(HwpxEntryCrypto {
            path,
            checksum,
            iv,
            salt,
            iterations,
            key_size,
        });
    }
    Ok(entries)
}

fn derive_hwpx_key(
    prf: HwpxPbkdf2Prf,
    password: &[u8],
    entry: &HwpxEntryCrypto,
) -> Result<Vec<u8>, PasswordCryptoError> {
    let start_key = Sha256::digest(password);
    let mut key = vec![0_u8; entry.key_size];
    let result = match prf {
        HwpxPbkdf2Prf::HmacSha1 => {
            pbkdf2::<HmacSha1>(&start_key, &entry.salt, entry.iterations, &mut key)
        }
        HwpxPbkdf2Prf::HmacSha256 => {
            pbkdf2::<HmacSha256>(&start_key, &entry.salt, entry.iterations, &mut key)
        }
    };
    result.map_err(|_| {
        PasswordCryptoError::HwpxUnsupported("PBKDF2 키 유도에 실패했습니다".to_string())
    })?;
    Ok(key)
}

fn hwpx_plaintext_limit(path: &str) -> usize {
    if path.to_ascii_lowercase().starts_with("bindata/") {
        HWPX_MAX_BINDATA_SIZE
    } else {
        HWPX_MAX_XML_SIZE
    }
}

fn is_hwpx_xml_budget_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".xml") || lower.ends_with(".hpf") || lower == "preview/prvtext.txt"
}

fn read_hwpx_xml_limited<R: Read>(
    reader: &mut R,
    path: &str,
    remaining: &mut usize,
) -> Result<Vec<u8>, PasswordCryptoError> {
    let allowance = HWPX_MAX_XML_SIZE.min(*remaining);
    let mut bytes = Vec::new();
    let result = reader.take(allowance as u64 + 1).read_to_end(&mut bytes);
    *remaining = remaining.saturating_sub(bytes.len());
    if bytes.len() > allowance {
        return Err(if allowance < HWPX_MAX_XML_SIZE {
            PasswordCryptoError::HwpxXmlReadBudgetExceeded {
                path: path.into(),
                max_bytes: HWPX_TOTAL_XML_READ_BYTES,
            }
        } else {
            PasswordCryptoError::HwpxEntryLimitExceeded {
                path: path.into(),
                max_bytes: HWPX_MAX_XML_SIZE,
            }
        });
    }
    result.map_err(|error| PasswordCryptoError::HwpxZip(format!("{path} 읽기 실패: {error}")))?;
    Ok(bytes)
}

fn inflate_hwpx_raw_deflate(
    data: &[u8],
    path: &str,
    xml_remaining: &mut usize,
) -> Result<Vec<u8>, PasswordCryptoError> {
    if is_hwpx_xml_budget_path(path) {
        return read_hwpx_xml_limited(
            &mut DeflateDecoder::new(Cursor::new(data)),
            path,
            xml_remaining,
        );
    }
    let max_bytes = hwpx_plaintext_limit(path);
    let mut plaintext = Vec::new();
    DeflateDecoder::new(Cursor::new(data))
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut plaintext)
        .map_err(|_| PasswordCryptoError::WrongPasswordOrCorruptPayload)?;
    if plaintext.len() > max_bytes {
        return Err(PasswordCryptoError::HwpxEntryLimitExceeded {
            path: path.to_string(),
            max_bytes,
        });
    }
    Ok(plaintext)
}

fn decrypt_hwpx_entry(
    password: &[u8],
    entry: &HwpxEntryCrypto,
    ciphertext: &[u8],
    xml_remaining: &mut usize,
) -> Result<Vec<u8>, PasswordCryptoError> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return Err(PasswordCryptoError::WrongPasswordOrCorruptPayload);
    }
    for prf in [HwpxPbkdf2Prf::HmacSha1, HwpxPbkdf2Prf::HmacSha256] {
        let key = derive_hwpx_key(prf, password, entry)?;
        let mut blocks = ciphertext.to_vec();
        let Ok(cipher) = Decryptor::<Aes256>::new_from_slices(&key, &entry.iv) else {
            continue;
        };
        let Ok(decrypted) = cipher.decrypt_padded::<NoPadding>(&mut blocks) else {
            continue;
        };
        let plaintext = match inflate_hwpx_raw_deflate(decrypted, &entry.path, xml_remaining) {
            Ok(plaintext) => plaintext,
            Err(error @ PasswordCryptoError::HwpxEntryLimitExceeded { .. }) => return Err(error),
            Err(error @ PasswordCryptoError::HwpxXmlReadBudgetExceeded { .. }) => {
                return Err(error)
            }
            Err(_) => continue,
        };
        let checksum = Sha256::digest(&plaintext[..plaintext.len().min(1024)]);
        if checksum.as_slice() == entry.checksum.as_slice() {
            return Ok(plaintext);
        }
    }
    Err(PasswordCryptoError::WrongPasswordOrCorruptPayload)
}

fn hwpx_local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|byte| *byte == b':').next().unwrap_or(name)
}

fn strip_hwpx_encryption_data(manifest: &[u8]) -> Result<Vec<u8>, PasswordCryptoError> {
    let mut reader = Reader::from_reader(manifest);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Vec::new());
    let mut buffer = Vec::new();
    let mut skipped_depth = 0_u32;

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Eof) => break,
            Ok(Event::Start(event))
                if hwpx_local_name(event.name().as_ref().as_bytes()) == b"encryption-data" =>
            {
                skipped_depth = 1;
            }
            Ok(Event::Start(_)) if skipped_depth > 0 => skipped_depth += 1,
            Ok(Event::End(_)) if skipped_depth > 1 => skipped_depth -= 1,
            Ok(Event::End(_)) if skipped_depth == 1 => skipped_depth = 0,
            Ok(Event::Empty(event)) if skipped_depth == 0 => writer
                .write_event(Event::Empty(event.into_owned()))
                .map_err(|_| {
                    PasswordCryptoError::HwpxXml("manifest 암호화 정보 제거 실패".to_string())
                })?,
            Ok(event) if skipped_depth == 0 => {
                writer.write_event(event.into_owned()).map_err(|_| {
                    PasswordCryptoError::HwpxXml("manifest 암호화 정보 제거 실패".to_string())
                })?
            }
            Ok(_) => {}
            Err(_) => {
                return Err(PasswordCryptoError::HwpxXml(
                    "manifest 암호화 정보 제거 중 XML 오류".to_string(),
                ));
            }
        }
        buffer.clear();
    }
    Ok(writer.into_inner())
}

fn read_zip_entry_limited<R: Read>(
    reader: &mut R,
    path: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, PasswordCryptoError> {
    let mut data = Vec::new();
    reader
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|error| PasswordCryptoError::HwpxZip(format!("{path} 읽기 실패: {error}")))?;
    if data.len() > max_bytes {
        return Err(PasswordCryptoError::HwpxEntryLimitExceeded {
            path: path.to_string(),
            max_bytes,
        });
    }
    Ok(data)
}

/// 암호 HWPX만 평문 ZIP으로 복원한다. 평문 HWPX는 `None`을 반환한다.
pub fn decrypt_hwpx_package(
    data: &[u8],
    password: &[u8],
) -> Result<Option<Vec<u8>>, PasswordCryptoError> {
    let mut source = ZipArchive::new(Cursor::new(data.to_vec()))
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    let mut xml_remaining = HWPX_TOTAL_XML_READ_BYTES;
    let manifest = match source.by_name(HWPX_MANIFEST_PATH) {
        Ok(mut file) => read_hwpx_xml_limited(&mut file, HWPX_MANIFEST_PATH, &mut xml_remaining)?,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(PasswordCryptoError::HwpxZip(error.to_string())),
    };
    let protected = parse_hwpx_manifest(&manifest)?;
    if protected.is_empty() {
        return Ok(None);
    }
    let protected_by_path: HashMap<&str, &HwpxEntryCrypto> = protected
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let plain_manifest = strip_hwpx_encryption_data(&manifest)?;
    let mut selected = HashSet::new();
    let mut destination = ZipWriter::new(Cursor::new(Vec::new()));

    for index in 0..source.len() {
        let mut input = source
            .by_index(index)
            .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
        let name = input.name().to_string();
        if input.is_dir() {
            destination
                .add_directory(name, SimpleFileOptions::default())
                .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
            continue;
        }
        let source_method = input.compression();
        let (payload, method) = if name == HWPX_MANIFEST_PATH {
            (plain_manifest.clone(), CompressionMethod::Deflated)
        } else {
            let bytes = if is_hwpx_xml_budget_path(&name) {
                read_hwpx_xml_limited(&mut input, &name, &mut xml_remaining)?
            } else {
                read_zip_entry_limited(&mut input, &name, HWPX_MAX_BINDATA_SIZE)?
            };
            if let Some(entry) = protected_by_path.get(name.as_str()) {
                selected.insert(entry.path.as_str());
                (
                    decrypt_hwpx_entry(password, entry, &bytes, &mut xml_remaining)?,
                    CompressionMethod::Deflated,
                )
            } else {
                (bytes, source_method)
            }
        };
        destination
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(method),
            )
            .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
        destination
            .write_all(&payload)
            .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    }

    if selected.len() != protected.len() {
        let missing = protected
            .iter()
            .find(|entry| !selected.contains(entry.path.as_str()))
            .map(|entry| entry.path.clone())
            .unwrap_or_else(|| "알 수 없는 경로".to_string());
        return Err(PasswordCryptoError::HwpxMissingEntry(missing));
    }
    destination
        .finish()
        .map(|cursor| Some(cursor.into_inner()))
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))
}

struct HwpxZipEntry {
    name: String,
    data: Vec<u8>,
    method: CompressionMethod,
    is_dir: bool,
}

struct HwpxEncryptedEntry {
    path: String,
    checksum: Vec<u8>,
    iv: [u8; 16],
    salt: [u8; 16],
    size: usize,
}

fn is_hwpx_protected_path(path: &str) -> bool {
    path.starts_with("BinData/")
        // [#3546] 차트 XML 은 문서 내용(데이터 값·라벨)이다. 종전에는
        // BinData/*.ooxml_chart 로 방출돼 위 분기로 암호화됐으나, 원형
        // Chart/chartN.xml 방출로 바뀌며 평문으로 남지 않도록 포함한다.
        // 복호 측은 암호화 manifest 기반이라 왕복은 대칭이다.
        || path.starts_with("Chart/")
        || path.starts_with("Preview/")
        || path == "settings.xml"
        || path == "Contents/header.xml"
        || (path.starts_with("Contents/")
            && path.ends_with(".xml")
            && path != "Contents/content.hpf")
}

fn hwpx_random_16() -> Result<[u8; 16], PasswordCryptoError> {
    let mut output = [0_u8; 16];
    getrandom::fill(&mut output).map_err(|error| PasswordCryptoError::Random(error.to_string()))?;
    Ok(output)
}

fn encrypt_hwpx_entry(
    path: &str,
    plaintext: &[u8],
    password: &[u8],
) -> Result<(Vec<u8>, HwpxEncryptedEntry), PasswordCryptoError> {
    // [lily] 한컴 2020 이후 암호 HWPX(`samples/HWP5-password-123456.hwpx`)는 엔트리마다
    // initialisation-vector 와 salt 에 같은 값을 쓴다(7개 엔트리 모두). 읽는 쪽이 둘 중
    // 하나만 써도 풀리도록 한컴과 같이 한 값을 둘 다에 쓴다.
    let salt = hwpx_random_16()?;
    let iv = salt;
    let entry = HwpxEntryCrypto {
        path: path.to_string(),
        checksum: Sha256::digest(&plaintext[..plaintext.len().min(1024)]).to_vec(),
        iv: iv.to_vec(),
        salt: salt.to_vec(),
        iterations: 1024,
        key_size: 32,
    };
    let key = derive_hwpx_key(HwpxPbkdf2Prf::HmacSha1, password, &entry)?;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(plaintext)
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    let mut compressed = encoder
        .finish()
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    compressed.resize((compressed.len() + 15) & !15, 0);
    let len = compressed.len();
    let ciphertext = Encryptor::<Aes256>::new_from_slices(&key, &iv)
        .map_err(|_| PasswordCryptoError::HwpxUnsupported("AES-256-CBC 초기화 실패".to_string()))?
        .encrypt_padded::<NoPadding>(&mut compressed, len)
        .map_err(|_| PasswordCryptoError::HwpxUnsupported("AES-256-CBC 암호화 실패".to_string()))?
        .to_vec();
    Ok((
        ciphertext,
        HwpxEncryptedEntry {
            path: path.to_string(),
            checksum: entry.checksum,
            iv,
            salt,
            size: plaintext.len(),
        },
    ))
}

fn xml_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn hwpx_media_type(path: &str) -> &'static str {
    let lowercase = path.to_ascii_lowercase();
    if lowercase.ends_with(".png") {
        "image/png"
    } else if lowercase.ends_with(".bmp") {
        "image/bmp"
    } else if lowercase.ends_with(".jpg") || lowercase.ends_with(".jpeg") {
        "image/jpeg"
    } else if lowercase == "settings.xml" {
        // [lily] 한컴 암호 HWPX manifest 는 settings.xml 을 text/xml 로 적는다.
        "text/xml"
    } else if lowercase.ends_with(".xml") {
        "application/xml"
    } else if lowercase.ends_with(".txt") {
        "text/xml"
    } else {
        "application/octet-stream"
    }
}

fn build_hwpx_manifest(entries: &[HwpxEncryptedEntry]) -> String {
    let mut output = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><odf:manifest xmlns:odf="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">"#,
    );
    for entry in entries {
        let checksum = base64::engine::general_purpose::STANDARD.encode(&entry.checksum);
        let iv = base64::engine::general_purpose::STANDARD.encode(entry.iv);
        let salt = base64::engine::general_purpose::STANDARD.encode(entry.salt);
        let _ = write!(
            output,
            r#"<odf:file-entry full-path="{}" media-type="{}" size="{}"><odf:encryption-data checksum-type="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0#sha256-1k" checksum="{}"><odf:algorithm algorithm-name="{}" initialisation-vector="{}"/><odf:key-derivation key-derivation-name="{}" key-size="32" iteration-count="1024" salt="{}"/><odf:start-key-generation start-key-generation-name="{}" key-size="32"/></odf:encryption-data></odf:file-entry>"#,
            xml_attribute(&entry.path),
            hwpx_media_type(&entry.path),
            entry.size,
            checksum,
            HWPX_AES_256_CBC,
            iv,
            HWPX_PBKDF2_NAME,
            salt,
            HWPX_SHA_256_START_KEY,
        );
    }
    output.push_str("</odf:manifest>");
    output
}

/// 평문 HWPX ZIP을 한컴 ODF AES-256-CBC password package로 만든다.
pub fn encrypt_hwpx_package(data: &[u8], password: &[u8]) -> Result<Vec<u8>, PasswordCryptoError> {
    let mut source = ZipArchive::new(Cursor::new(data.to_vec()))
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    let mut entries = Vec::with_capacity(source.len());
    let mut manifest = None;

    for index in 0..source.len() {
        let mut input = source
            .by_index(index)
            .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
        let name = input.name().to_string();
        let is_dir = input.is_dir();
        let data = if is_dir {
            Vec::new()
        } else {
            read_zip_entry_limited(&mut input, &name, HWPX_MAX_BINDATA_SIZE)?
        };
        if name == HWPX_MANIFEST_PATH {
            manifest = Some(data.clone());
        }
        entries.push(HwpxZipEntry {
            name,
            data,
            method: input.compression(),
            is_dir,
        });
    }
    let manifest = manifest
        .ok_or_else(|| PasswordCryptoError::HwpxMissingEntry(HWPX_MANIFEST_PATH.to_string()))?;
    if !parse_hwpx_manifest(&manifest)?.is_empty() {
        return Err(PasswordCryptoError::HwpxUnsupported(
            "이미 암호화된 HWPX의 암호 변경은 지원하지 않습니다".to_string(),
        ));
    }

    // [lily] 한컴은 암호 HWPX 에 미리보기 그림(Preview/PrvImage.png)을 넣지 않는다.
    // 같은 문서의 평문(`HWP5-nopassword-123456.hwpx`)에는 있고 암호본에는 없다.
    // 썸네일은 본문을 그대로 보여 주므로 한컴과 같이 뺀다.
    entries.retain(|entry| !entry.name.eq_ignore_ascii_case(HWPX_PREVIEW_IMAGE_PATH));

    let mut encrypted_entries = Vec::new();
    for entry in &mut entries {
        if is_hwpx_protected_path(&entry.name) {
            let (ciphertext, metadata) = encrypt_hwpx_entry(&entry.name, &entry.data, password)?;
            entry.data = ciphertext;
            entry.method = CompressionMethod::Stored;
            encrypted_entries.push(metadata);
        }
    }
    if encrypted_entries.is_empty() {
        return Err(PasswordCryptoError::HwpxUnsupported(
            "암호화할 HWPX 문서 항목이 없습니다".to_string(),
        ));
    }
    let encrypted_manifest = build_hwpx_manifest(&encrypted_entries).into_bytes();
    let mut destination = ZipWriter::new(Cursor::new(Vec::new()));
    for entry in entries {
        if entry.is_dir {
            destination
                .add_directory(entry.name, SimpleFileOptions::default())
                .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
            continue;
        }
        let (data, method) = if entry.name == HWPX_MANIFEST_PATH {
            (encrypted_manifest.as_slice(), CompressionMethod::Deflated)
        } else {
            (entry.data.as_slice(), entry.method)
        };
        destination
            .start_file(
                entry.name,
                SimpleFileOptions::default().compression_method(method),
            )
            .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
        destination
            .write_all(data)
            .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))?;
    }
    destination
        .finish()
        .map(|cursor| cursor.into_inner())
        .map_err(|error| PasswordCryptoError::HwpxZip(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hwp5_stream_roundtrip_preserves_partial_block() {
        for plaintext in [b"HWP5 password".as_slice(), b"0123456789abcdef".as_slice()] {
            let ciphertext = encrypt_hwp5_stream_raw(plaintext, b"password");
            assert_ne!(ciphertext, plaintext);
            assert_eq!(decrypt_hwp5_stream(&ciphertext, b"password"), plaintext);
        }
    }

    #[test]
    fn hwp5_decrypt_matches_external_vector() {
        let ciphertext: Vec<u8> = (0_u8..32).collect();
        assert_eq!(
            decrypt_hwp5_stream(&ciphertext, b"helloworld"),
            [
                0x00, 0x01, 0x3e, 0xec, 0x90, 0x3d, 0xbc, 0x26, 0xfa, 0xff, 0x9c, 0x6c, 0xfb, 0x35,
                0x48, 0x00, 0xbc, 0xaa, 0x14, 0x7b, 0x0e, 0xd1, 0x5c, 0x32, 0x21, 0x17, 0x37, 0xfa,
                0x97, 0x1d, 0xe3, 0x79,
            ]
        );
    }

    // [lily] 한컴 꼴 꼬리: payload + 0 채움 + [CRC32 블록][길이 블록] + 표식 + 본문 CRC32.
    #[test]
    fn hwp5_stream_carries_hancom_trailer() {
        let plain = "한컴 뷰어가 여는 암호 문서".repeat(40).into_bytes();
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&plain).unwrap();
        let payload = encoder.finish().unwrap();

        let ciphertext = encrypt_hwp5_stream(&payload, true, b"test1234");
        let padded = payload.len().div_ceil(16) * 16;
        assert_eq!(ciphertext.len(), padded + 32 + 8);
        assert_eq!(
            &ciphertext[ciphertext.len() - 8..ciphertext.len() - 4],
            &HWP5_TRAILER_MAGIC.to_le_bytes()
        );
        let trailer = inspect_hwp5_stream_trailer(&ciphertext, b"test1234").expect("trailer");
        assert_eq!(
            trailer,
            Hwp5StreamTrailer {
                padded_payload_len: padded,
                plain_crc32: crc32fast::hash(&plain),
                plain_size: plain.len() as u32,
            }
        );
        assert!(inspect_hwp5_stream_trailer(&ciphertext, b"wrong").is_none());

        let decrypted = decrypt_hwp5_stream(&ciphertext, b"test1234");
        assert_eq!(decrypted.len(), padded);
        assert_eq!(&decrypted[..payload.len()], payload.as_slice());
        assert!(decrypted[payload.len()..].iter().all(|byte| *byte == 0));
        let mut inflated = Vec::new();
        DeflateDecoder::new(decrypted.as_slice())
            .read_to_end(&mut inflated)
            .unwrap();
        assert_eq!(inflated, plain);
    }

    #[test]
    fn hwp5_trailer_aligned_payload_has_no_padding_and_raw_streams_count_themselves() {
        let payload = [7_u8; 32];
        let ciphertext = encrypt_hwp5_stream(&payload, false, b"pw");
        assert_eq!(ciphertext.len(), 32 + 32 + 8);
        let trailer = inspect_hwp5_stream_trailer(&ciphertext, b"pw").unwrap();
        assert_eq!(trailer.padded_payload_len, 32);
        assert_eq!(trailer.plain_crc32, crc32fast::hash(&payload));
        assert_eq!(trailer.plain_size, 32);
        assert_eq!(decrypt_hwp5_stream(&ciphertext, b"pw"), payload);
    }

    fn sample(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    struct ManifestEntry {
        path: String,
        media_type: String,
        iv: String,
        salt: String,
    }

    fn manifest_entries(package: &[u8]) -> Vec<ManifestEntry> {
        let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
        let mut manifest = String::new();
        archive
            .by_name(HWPX_MANIFEST_PATH)
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        let document = XmlDocument::parse(&manifest).unwrap();
        document
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == "file-entry")
            .map(|entry| {
                let encryption = hwpx_child(entry, "encryption-data").unwrap();
                ManifestEntry {
                    path: hwpx_attribute(entry, "full-path").unwrap(),
                    media_type: hwpx_attribute(entry, "media-type").unwrap(),
                    iv: hwpx_attribute(
                        hwpx_child(encryption, "algorithm").unwrap(),
                        "initialisation-vector",
                    )
                    .unwrap(),
                    salt: hwpx_attribute(hwpx_child(encryption, "key-derivation").unwrap(), "salt")
                        .unwrap(),
                }
            })
            .collect()
    }

    fn zip_names(package: &[u8]) -> Vec<String> {
        let archive = ZipArchive::new(Cursor::new(package)).unwrap();
        archive.file_names().map(str::to_string).collect()
    }

    // [lily] 같은 문서의 한컴 평문/암호 HWPX 쌍과 우리 출력의 꼴을 맞춘다.
    #[test]
    fn hwpx_package_matches_hancom_encrypted_layout() {
        let hancom = sample("HWP5-password-123456.hwpx");
        let plain = sample("HWP5-nopassword-123456.hwpx");
        let ours = encrypt_hwpx_package(&plain, b"123456").unwrap();

        let hancom_entries = manifest_entries(&hancom);
        let our_entries = manifest_entries(&ours);
        let key = |entries: &[ManifestEntry]| {
            let mut pairs: Vec<(String, String)> = entries
                .iter()
                .map(|entry| (entry.path.to_ascii_lowercase(), entry.media_type.clone()))
                .collect();
            pairs.sort();
            pairs
        };
        assert_eq!(key(&our_entries), key(&hancom_entries));
        for entries in [&hancom_entries, &our_entries] {
            assert!(entries.iter().all(|entry| entry.iv == entry.salt));
        }

        for package in [&hancom, &ours] {
            assert!(!zip_names(package)
                .iter()
                .any(|name| name.eq_ignore_ascii_case(HWPX_PREVIEW_IMAGE_PATH)));
            let mut archive = ZipArchive::new(Cursor::new(package.as_slice())).unwrap();
            for entry in manifest_entries(package) {
                let file = archive.by_name(&entry.path).unwrap();
                assert_eq!(
                    file.compression(),
                    CompressionMethod::Stored,
                    "{}",
                    entry.path
                );
                assert!(file.size().is_multiple_of(16), "{}", entry.path);
            }
        }

        let ours_plain = decrypt_hwpx_package(&ours, b"123456").unwrap().unwrap();
        let hancom_plain = decrypt_hwpx_package(&hancom, b"123456").unwrap().unwrap();
        for package in [&ours_plain, &hancom_plain] {
            let mut archive = ZipArchive::new(Cursor::new(package.as_slice())).unwrap();
            let mut section = String::new();
            archive
                .by_name("Contents/section0.xml")
                .unwrap()
                .read_to_string(&mut section)
                .unwrap();
            assert!(section.contains("<hs:sec"));
        }
        assert!(decrypt_hwpx_package(&ours, b"wrong").is_err());
    }

    // [lily] 한컴 fixture 의 문서 속성 앞붙이 256바이트가 LCG 띠(시드 0x00673C44)와 같다.
    #[test]
    fn hwp5_doc_properties_prefix_matches_hancom_fixture() {
        const HANCOM: &str = "bebebebebe8e1818181818181818188e8e8e8e8e8e8e8ecccccccccccccccccccccccccccccc383838383838383838383838bfbfbfbfbfbfbfb6b6b6b6b6b6b6b6b6b69999999999999999999999999909090977777777777777777759595959595959595959595959595959e1e1e18989fbfbfbfbfbfbfbfbfbfb0f0f0f0f0f0f0f0f0f0f0f0f0f0fffffffffffff03030303030303030303eaeaeaeaeaeaeaeaeaeaeaea75767676040404040404040404040404044949494949acacacacacac6c6c6c6c6c6c6c6ce0e0e0e0e0fefefefefefefefefefefefefefed9d9d9d9d9d9d9d9d9d9d9d9d9d92a2a2a2a2a2a2a2a2a2d2d2d2d2d2d2d2d2d2d2d2d2d";
        let expected: Vec<u8> = (0..HANCOM.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&HANCOM[index..index + 2], 16).unwrap())
            .collect();
        assert_eq!(hwp5_doc_properties_prefix(0x0067_3C44).to_vec(), expected);
    }

    #[test]
    fn hwp5_doc_properties_prefix_round_trip() {
        let props = [
            1_u8, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0x45, 0, 0, 0,
        ];
        let mut doc_info = (16_u32 | ((props.len() as u32) << 20))
            .to_le_bytes()
            .to_vec();
        doc_info.extend_from_slice(&props);
        doc_info.extend_from_slice(&(17_u32 | (4 << 20)).to_le_bytes());
        doc_info.extend_from_slice(&[9, 9, 9, 9]);

        let wrapped = add_hwp5_password_doc_properties_prefix(&doc_info).unwrap();
        assert_eq!(wrapped.len(), doc_info.len() + 256);
        assert_eq!(
            u32::from_le_bytes(wrapped[..4].try_into().unwrap()) >> 20,
            282
        );
        assert_eq!(&wrapped[4 + 256..4 + 282], &props);
        assert_eq!(
            strip_hwp5_password_doc_properties_prefix(&wrapped).unwrap(),
            doc_info
        );
        assert!(strip_hwp5_password_doc_properties_prefix(&doc_info).is_none());
    }
}
