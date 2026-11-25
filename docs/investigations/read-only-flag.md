# Table lock ("Read-Only") evidence

Investigation date: 2026-11-24. Beyond's File Summary "Read-Only:" field shows
the table lock. It is bit 0 of the `u16` at payload offset `0x18` of the table
settings record (master directory entry 2, 32 payload bytes; offset 28 in the
decoded component, including its 4-byte header).

## Artifact and method

- Target: `Brwpro.exe`, SHA-256
  `f9c2a065f6b7c110842f9f4f5eea492f7ff1969df50994e81f95cfe105230bae`.
- Static: GNU objdump. REA identified the file, but no native provider was
  configured, so these are shell observations and not REA Evidence records.
- Runtime: File Summary of writable copies, some with a patched settings record.

## Settings record fields, observed in instructions

The validator at `0x140232790` requires width 1, rank 1 and extent `0x20`.

| Payload offset | Native read | Meaning |
| --- | --- | --- |
| `+0x02` | `0x1402328d8`, `movsx eax,WORD PTR [rsi+0x2]` | missing-value mode: 0, 1 or 3, else "Invalid Settings for Missing Values" |
| `+0x18` | `0x1402328bc`, `movsx r14d,WORD PTR [rsi+0x18]` | table flags; any bit above 3 logs "Reserved table flags are set." |

At `0x140232af7`, `test r14b,0x1` selects "File is locked." or "File is not
locked." Bit 3 logs "File contains no data." unless the file type allows it.
Bits 1 and 2 were not resolved beyond this read.

The loader keeps the flags word at `table+0x187f` (`0x1401e6254`). The lock
getter at `0x1401df416` returns that byte `& 1`, and the setter at `0x1401dff0e`
/ `0x1401dff23` sets or clears bit 0. The open check at `0x1401e59ee` treats a
table as read-only if bit 0 is set or a separate open-state byte
(`table+0x1504`) is nonzero.

## File Summary results

All 31 development files in `training.json` and `legacy.json` agree with bit 0:

| Files | Missing-value mode | Bit 0 | Read-Only |
| --- | --- | --- | --- |
| 25 | 3 | 1 | Yes |
| `00060117`, `PROVIND`, `PROVSIC3-1`, `PROVSIC3`, `PRVNAIC1` | 0 | 1 | Yes |
| `EMPLOY1` | 3 | 0 | No |

Beyond's four sample tables are also locked: three with mode 1, and `Oecd.ivt`
with mode 3.

Patched copies, each changing only the settings record:

| Source | Change | Read-Only |
| --- | --- | --- |
| `Products.ivt`, `PROVIND.IVT` | flags 0 | No |
| `EMPLOY1.ivt` | flags 1, 5 or 0x81 | Yes |
| `EMPLOY1.ivt` | flags 4 or 0x80 | No |
| `EMPLOY1.ivt` | `0xff` at payload 0 or 1; `1` at payload 25, 26 or 27 | No |
| `EMPLOY1.ivt` | mode 0, 1 or 3 | No |
| `Products.ivt` | mode 0, 1 or 3 | Yes |

Flags with bit 1 set made Beyond refuse the patched file, locked or not.

## Limits

- File Summary also says Yes for an unlocked table in a file with the Windows
  read-only attribute. pyivt reports only the stored lock, so ground truth must
  come from writable files. `scripts/generate_expected_metadata.py` enforces it.
- File → Lock was not exercised: the installed Professional Browser has no such
  command. `EMPLOY1` is a naturally unlocked table.
- The unlocked ground truth is one original file plus the patched copies.
- If the settings record is missing or malformed, `read_only` is `None`.
