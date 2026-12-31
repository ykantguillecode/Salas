<p align="center"><img src="assets/logo/salas-256.png" width="128" alt="Salas logo"></p>

# Salas

> **Free, open source DNA cloning and sequence analysis: plasmid maps, restriction digests, PCR primers and alignments.**

**[⬇ Download the latest release](https://github.com/ykantguillecode/Salas/releases/latest)** · Beta. Linux, Windows and macOS.

<p align="center"><img src="docs/screenshot.png" alt="Salas circular plasmid map with restriction sites" width="800"></p>

A desktop application for analysing and cloning DNA, RNA and protein sequences, written in Rust with [egui](https://github.com/emilk/egui). The interface is available in English and Spanish. Its workflow follows SnapGene's (map, sequence, enzymes, features, primers and history), with partial parity described below.

**Version 1.0.0-beta.5.** This is a beta: the features work and are tested, but some models are deliberately reduced. Those shortcuts are declared in the code (`shortcut:` comments) and in the in-app help.

## Name

Named after Margarita Salas (1938–2019), the Spanish biochemist who worked on the φ29 DNA polymerase. The project was previously called GenoTools.

## Features

- **Documents:** circular and linear maps, a sequence view with annotations, search, translation, ORFs, undoable history, an info panel and several documents open at once. Sessions are saved as `.grsx`.
- **Restriction enzymes:** unique and multiple cutters, digests, simulated gels (with size markers and lanes from other open documents) and methylation.
- **Cloning:** restriction, Gibson, NEBuilder HiFi, In-Fusion, TA/GC, TOPO, Golden Gate and Gateway cloning, oligo annealing, PCR, overlap-extension PCR and site-directed or silent mutagenesis.
- **Primers:** design, Tm, dimers and hairpins.
- **Structure:** DNA and RNA folding (minimum free energy plus alternatives). The DNA multiloop uses Table S2 of the supplement to SantaLucia and Hicks (2004) and extrapolates linearly outside it. RNA uses a reduced NNDB model.
- **Sequencing:** `.ab1` chromatograms, FASTQ, consensus, reports and contig assembly.
- **Alignments:** multiple alignments (aligned FASTA, Clustal, PHYLIP) and cDNA-to-genomic alignment with introns.
- **Other:** CRISPR guides (SpCas9, NGG), reading frames across fusions, codon usage, map printing and PDF/SVG export.

**Input formats:** FASTA, GenBank, EMBL, GFF3, UniProt/Swiss-Prot, SnapGene `.dna`, Gene Construction Kit `.gck`, DNA Strider/Serial Cloner `.xdna` and `.xprt`, ABI `.ab1`, FASTQ and alignments.

Menus and dialogs share one behaviour: context menus group actions in the same order, Esc cancels, Enter runs the primary button, and `Ctrl+1` to `Ctrl+6` follow the order of the view tabs.

## Known limits

- Parity with SnapGene is partial. The comparison is in [`docs/snapgene-parity-review.md`](docs/snapgene-parity-review.md).
- Folding is limited to 3000 nt. Alternative structures are computed only up to 450 nt for DNA and 400 nt for RNA. Folding 3000 nt takes about a minute and can be cancelled.
- DNA folding energies are computed at 37 °C in 1 M NaCl, with no salt correction.
- cDNA-to-genomic alignment is reduced: the genomic sequence is limited to 200 kb in the interface.
- Graphical snapshot tests depend on the machine and graphics adapter, so CI skips them. Run them locally.

## Building

You need stable Rust with edition 2024 support (1.85 or later). On Linux you also need the GTK and windowing libraries:

```bash
sudo apt-get install -y libgtk-3-dev libwayland-dev libx11-xcb-dev libxkbcommon-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
cargo run --release -p salas
```

Tests, on machines with little memory:

```bash
nice cargo test --workspace -j2 -- --test-threads=2
```

### Debian package

```bash
packaging/build-deb.sh        # writes dist/salas_1.0.0~beta.5_<arch>.deb
sudo apt install ./dist/salas_*.deb
```

The package depends on the glibc version of the machine that built it, so build it on the oldest distribution you want to support. Regenerate the logo with `python3 packaging/make_logo.py` (requires Pillow).

### Desktop integration: what there is and what there is not

There is:

- `salas <file>` opens the file (the `.desktop` uses `%f`).
- `salas thumbnail -s <size> <input> <output.png>` renders the map without a window.
- `salas search <query>` prints matching sequences from the recent folders as JSON.
- A `.thumbnailer` and the `.grsx` MIME type, installed by the Linux packages (GNOME, Plasma 6.6 or later).
- KRunner and GNOME Shell search (Linux, `.deb` and `.rpm`): `salas search-provider` is a D-Bus session service that looks in the recent folders and `~/Documents` for names or accessions of three letters or more; choosing a result opens the file.
- File > Send to Severo.

There is not:

- macOS Quick Look extension or Spotlight importer: they need Xcode and signing. An appex would call `salas thumbnail -s 512 <in> <out.png>`.
- Windows thumbnail provider: it needs a separate COM DLL.
- Search provider from the AppImage: the D-Bus service is only registered by the `.deb` and `.rpm` packages.

## License

Salas is free software under the **GNU General Public License, version 3 or later** (GPL-3.0-or-later). The full text is in [`LICENSE`](LICENSE). The data in `assets/` is GPL-compatible; the Inter font is distributed under the SIL Open Font License 1.1.
