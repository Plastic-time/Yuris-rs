# YU-RIS file formats

Each format has its own file. Every claim is marked as one of the following:

- **Observed**: seen directly in game files or in the original engine.
- **Derived**: follows from observed facts.
- **Inferred**: a hypothesis that still needs checking.

Claims also state which engine versions they were checked against, using the
`YSTB` version field.

## Executables behind the addresses

Addresses such as `0x43e4e4` only mean something in one particular build. The
notes use these:

| Title | YSTB | File | Bytes | SHA-256 |
| --- | ---: | --- | ---: | --- |
| Four-leaf | 247 | `Four-leaf.exe` | 610304 | 07f87c19c1de1ee72ee640f56b9c74c3597bf351dd696357bcddaa1548229a0f |
| えろげー！～Hもゲームも開発三昧～ | 290 | `eroge~.exe` | 1083392 | f2fadf35c058158c09d11ffba97b554269e9f306716bcfb0426663d3cc873b73 |
| euphoria | 500 | `euphoria.exe` | 2012160 | d5c7579a122a9f0e22dd8cc8897ef892972026516dc78fb3c8f0f4838b1d3ed8 |
| euphoria, 1.02 update | 500 | `euphoria.exe` | 2012672 | d30b992fc56a9e7ae8c3235664e929cd47eeaaa12ad74f8ddf8b7e15dec3184d |
| Erewhon | 481 | `erewhon.exe` | 2224640 | a2e27ed71683b760ef203b4683ec6e2e99d3d99cf5700694913ed57ebbc63aaf |
| Maggot baits | 481 | `maggotbaits.exe` | 3628032 | 4c4f99dfd6cef0f999b8e66a941ed288c96670ade4be47ddd1a08c5979e7bf56 |
| フラテルニテ HDリマスター | 481 | `fraternite_hd.exe` | 3630080 | a9171c872919844fac3c0fa91d9e581ca43dba17f9f5271d64a9c7e57822a4c7 |
| 猫忍えくすはーと | 555 | `nekonin.exe` | 3522560 | 5cced8288909ac9f6d276346e2139ca806cc95704eb1e50c458b34cb5fab79d5 |
| 猫忍えくすはーと, Steam edition | 555 | `nekonin.exe` | 2116608 | bda6e9ba11a9b2da420842ec9148a84746d163d32df123f07113921d591a059f |
| 竜姫ぐーたらいふ | 555 | `drapri.exe` | 2114048 | a5661c0ba64c49172c3a5b576c259b32fe4fa9a046cbf6eb390a0f232c63d3d7 |
| SACRIFICE VILLAINS | 555 | `sacrifice_villains.exe` | 3520000 | 11ac690546c292818a1bcc6ce21e1c56deb44b475123d390bb7042cb6d18b916 |

An address for 猫忍えくすはーと refers to the disc edition unless the text names the
Steam one.

Some of the euphoria addresses were read from the 1.02 update instead of the disc.
Instruction for instruction, 99.5% of the disc build's engine code also occurs in
the update, but much of it sits at different addresses, so check both builds when a
euphoria address doesn't line up.
