"""Pinned upstream source archives for io.gizlet.runtime-mono (SHA-256 verified)."""

load("@gizlet_os//third_party:pinned_files.bzl", "pinned_files_extension")

FNA3D_VERSION = "26.12"
FNA3D_COMMIT = "bdef55ae4255dfdadcb876dccf5534d4386d2d06"
FNA3D_ARCHIVE = "FNA3D-26.12.tar.gz"
FNA3D_URL = "https://github.com/FNA-XNA/FNA3D/archive/" + FNA3D_COMMIT + ".tar.gz"
FNA3D_SHA256 = "210aef049c401d11b9a2e5d674c52ce4a9e243a9c8df1ee0f3eed9d02cb70577"

MOJOSHADER_VERSION = "ad5dff84830c"
MOJOSHADER_COMMIT = "ad5dff84830c2863c841f4b1f4e3df78c705b383"
MOJOSHADER_ARCHIVE = "mojoshader-ad5dff84830c.tar.gz"
MOJOSHADER_URL = "https://github.com/icculus/mojoshader/archive/" + MOJOSHADER_COMMIT + ".tar.gz"
MOJOSHADER_SHA256 = "728ff9098115059c4012895b7a85065688c857fdadf9fbc04484fec8c7be3081"

FAUDIO_VERSION = "26.12"
FAUDIO_COMMIT = "fc207d37223bc93d8e00e0db6f679b289d08e8e3"
FAUDIO_ARCHIVE = "FAudio-26.12.tar.gz"
FAUDIO_URL = "https://github.com/FNA-XNA/FAudio/archive/" + FAUDIO_COMMIT + ".tar.gz"
FAUDIO_SHA256 = "32e5b9d1c16e2e8dcb8ef7806ce5bb883945cc56bff3788ee257ba09191fa395"

THEORAFILE_VERSION = "70fef0f8f387"
THEORAFILE_COMMIT = "70fef0f8f38727da61039a23c7003f481f583e1c"
THEORAFILE_ARCHIVE = "Theorafile-70fef0f8f387.tar.gz"
THEORAFILE_URL = "https://github.com/FNA-XNA/Theorafile/archive/" + THEORAFILE_COMMIT + ".tar.gz"
THEORAFILE_SHA256 = "3373b546da53da916e59aabe45fc2bd1a42522906f005fb4dc44004bd59f010f"

SDL2_VERSION = "2.32.10"
SDL2_ARCHIVE = "SDL2-2.32.10.tar.gz"
SDL2_URL = "https://github.com/libsdl-org/SDL/releases/download/release-2.32.10/" + SDL2_ARCHIVE
SDL2_SHA256 = "5f5993c530f084535c65a6879e9b26ad441169b3e25d789d83287040a9ca5165"

upstream = pinned_files_extension(
    name = "upstream",
    files = {
        FNA3D_ARCHIVE: [FNA3D_URL, FNA3D_SHA256],
        MOJOSHADER_ARCHIVE: [MOJOSHADER_URL, MOJOSHADER_SHA256],
        FAUDIO_ARCHIVE: [FAUDIO_URL, FAUDIO_SHA256],
        THEORAFILE_ARCHIVE: [THEORAFILE_URL, THEORAFILE_SHA256],
        SDL2_ARCHIVE: [SDL2_URL, SDL2_SHA256],
    },
    doc = "Provides SHA-256 pinned FNA3D 26.12, MojoShader, FAudio 26.12, Theorafile, and SDL2 2.32.10 source archives.",
)
