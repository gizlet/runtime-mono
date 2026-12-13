using System;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Numerics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using System.Xml.Linq;

internal static class MonoFnaSmoke
{
    private const uint ExpectedFnaVersion = 261200; // 0.26.12.0
    private const uint SdlInitAudio = 0x00000010;
    private const uint FaudioDefaultProcessor = 0xFFFFFFFF;

    [StructLayout(LayoutKind.Sequential)]
    private struct SdlVersion
    {
        public byte Major;
        public byte Minor;
        public byte Patch;
    }

    [DllImport("libc", EntryPoint = "geteuid")]
    private static extern uint GetEuid();

    [DllImport("SDL2.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern void SDL_GetVersion(out SdlVersion ver);

    [DllImport("SDL2.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr SDL_GetPlatform();

    [DllImport("SDL2", EntryPoint = "SDL_Init", CallingConvention = CallingConvention.Cdecl)]
    private static extern int SDL_Init(uint flags);

    [DllImport("SDL2", EntryPoint = "SDL_Quit", CallingConvention = CallingConvention.Cdecl)]
    private static extern void SDL_Quit();

    [DllImport("FNA3D.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint FNA3D_LinkedVersion();

    [DllImport("FNA3D", EntryPoint = "FNA3D_LinkedVersion", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint FNA3D_LinkedVersionNoExt();

    [DllImport("FAudio.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint FAudioLinkedVersion();

    [DllImport("FAudio", EntryPoint = "FAudioLinkedVersion", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint FAudioLinkedVersionNoExt();

    [DllImport("FAudio.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint FAudioCreate(out IntPtr audio, uint flags, uint processor);

    [DllImport("FAudio.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern uint FAudio_Release(IntPtr audio);

    [DllImport("libtheorafile", CallingConvention = CallingConvention.Cdecl)]
    private static extern int tf_fopen(
        [MarshalAs(UnmanagedType.LPStr)] string fname,
        IntPtr file
    );

    [DllImport("SDL2")]
    private static extern uint SDL_WasInit(uint flags);
    [DllImport("SDL2")]
    private static extern int SDL_GL_GetAttribute(int attr, out int value);
    [DllImport("SDL2")]
    private static extern int SDL_GL_SetAttribute(int attr, int value);

    private static void Assert(bool cond, string message)
    {
        if (!cond)
        {
            throw new InvalidOperationException("ASSERTION FAILED: " + message);
        }
    }

    public static int Main(string[] args)
    {
        uint uid = GetEuid();
        Console.WriteLine("UID={0}", uid);
        if (args.Length > 0 && args[0] == "--expect-uid")
        {
            uint expectedUid = uint.Parse(args[1]);
            Assert(uid == expectedUid, $"expected uid {expectedUid}, got {uid}");
        }

        if (args.Length > 2 && args[2] == "--desktop")
        {
            Assert(args.Length == 4 && args[3] == "one argument", "argument boundaries");
            string target = typeof(MonoFnaSmoke).Assembly.Location;
            Assert(AppDomain.CurrentDomain.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar) ==
                   Path.GetDirectoryName(target), "application base");
            Assert(AppDomain.CurrentDomain.SetupInformation.ConfigurationFile == target + ".config", "target config");
            Assert(SDL_WasInit(0x20) == 0x20, "video initialized");
            Assert(SDL_Init(0x20) == 0, "second video init");
            Assert(SDL_GL_GetAttribute(21, out int profile) == 0 && profile == 0, "desktop profile");
            Assert(SDL_GL_SetAttribute(21, 4) == 0 && SDL_GL_GetAttribute(21, out profile) == 0 && profile == 4, "explicit GLES");
            SDL_Quit();
            Console.WriteLine("SDL_DESKTOP_OK");
            return 17;
        }
        Assert(SDL_WasInit(0x20) == 0, "plain mono must not initialize video");

        // 1. Verify Mono runtime + net4.x/4.7.2 BCL + Facades (RuntimeInformation, System.Numerics, Linq, Xml.Linq, Tasks)
        Type monoRuntime = Type.GetType("Mono.Runtime");
        Assert(monoRuntime != null, "Mono.Runtime type missing");
        var getDisplayName = monoRuntime.GetMethod("GetDisplayName", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static);
        string monoName = getDisplayName != null ? (string)getDisplayName.Invoke(null, null) : "unknown";
        Console.WriteLine("MONO_RUNTIME={0}", monoName);

        var nums = new List<int> { 1, 2, 3, 4, 5 }.Where(x => x % 2 == 1).Sum();
        Assert(nums == 9, "LINQ sum failed");

        var xml = new XElement("gizlet", new XAttribute("runtime", "mono"), "ok");
        Assert(xml.Attribute("runtime")?.Value == "mono", "System.Xml.Linq failed");

        var vec = Vector2.Normalize(new Vector2(3.0f, 4.0f));
        Assert(Math.Abs(vec.Length() - 1.0f) < 1e-4f, "System.Numerics failed");

        int taskVal = Task.Run(() => 42).GetAwaiter().GetResult();
        Assert(taskVal == 42, "System.Threading.Tasks failed");

        // Verify System.Native (libmono-native.so) and MonoPosixHelper (libMonoPosixHelper.so + Runtime 1 libz.so.1).
        string cwd = Directory.GetCurrentDirectory();
        Assert(!string.IsNullOrEmpty(cwd), "Directory.GetCurrentDirectory failed");
        byte[] payload = Encoding.UTF8.GetBytes("gizlet-runtime-mono-deflate-roundtrip-check");
        using (var compressed = new MemoryStream())
        {
            using (var ds = new DeflateStream(compressed, CompressionMode.Compress, true))
            {
                ds.Write(payload, 0, payload.Length);
            }
            compressed.Position = 0;
            using (var decompressed = new MemoryStream())
            using (var ds = new DeflateStream(compressed, CompressionMode.Decompress))
            {
                ds.CopyTo(decompressed);
                Assert(Encoding.UTF8.GetString(decompressed.ToArray()) == Encoding.UTF8.GetString(payload),
                    "DeflateStream (MonoPosixHelper + libz) roundtrip failed");
            }
        }
        Console.WriteLine("ARCH={0}", RuntimeInformation.ProcessArchitecture);
        Assert(RuntimeInformation.ProcessArchitecture == Architecture.Arm64, "expected Arm64 process architecture");
        Console.WriteLine("BCL_OK=1");

        // 2. Verify etc/mono/config dllmap -> Runtime 1 libSDL2-2.0.so.0
        SDL_GetVersion(out SdlVersion sdlVer);
        string platform = Marshal.PtrToStringAnsi(SDL_GetPlatform()) ?? string.Empty;
        Console.WriteLine("SDL2={0}.{1}.{2} ({3})", sdlVer.Major, sdlVer.Minor, sdlVer.Patch, platform);
        Assert(sdlVer.Major == 2 && sdlVer.Minor == 32 && sdlVer.Patch == 10, "unexpected SDL2 version");
        Assert(platform == "Linux", "unexpected SDL2 platform");

        int sdlRc = SDL_Init(SdlInitAudio);
        Assert(sdlRc == 0, "SDL_Init(SDL_INIT_AUDIO) failed with " + sdlRc);

        // 3. Verify etc/mono/config dllmap -> libFNA3D.so.0 (both FNA3D.dll and FNA3D)
        uint fna3dVer = FNA3D_LinkedVersion();
        uint fna3dVer2 = FNA3D_LinkedVersionNoExt();
        Console.WriteLine("FNA3D={0}", fna3dVer);
        Assert(fna3dVer == ExpectedFnaVersion && fna3dVer2 == ExpectedFnaVersion,
            $"unexpected FNA3D version {fna3dVer}/{fna3dVer2}");

        // 4. Verify etc/mono/config dllmap -> libFAudio.so.0 (and live FAudioCreate against Runtime 1 SDL2)
        uint faudioVer = FAudioLinkedVersion();
        uint faudioVer2 = FAudioLinkedVersionNoExt();
        Console.WriteLine("FAUDIO={0}", faudioVer);
        Assert(faudioVer == ExpectedFnaVersion && faudioVer2 == ExpectedFnaVersion,
            $"unexpected FAudio version {faudioVer}/{faudioVer2}");

        uint faRc = FAudioCreate(out IntPtr audio, 0, FaudioDefaultProcessor);
        Assert(faRc == 0 && audio != IntPtr.Zero, "FAudioCreate failed with " + faRc);
        FAudio_Release(audio);
        Console.WriteLine("FAUDIO_CREATE_OK=1");

        SDL_Quit();

        // 5. Verify etc/mono/config dllmap -> libtheorafile.so
        IntPtr tfBuf = Marshal.AllocHGlobal(4096);
        try
        {
            for (int i = 0; i < 4096; i++)
            {
                Marshal.WriteByte(tfBuf, i, 0);
            }
            int tfRc = tf_fopen("/nonexistent-gizlet-mono-smoke.ogv", tfBuf);
            Console.WriteLine("THEORAFILE_RC={0}", tfRc);
            Assert(tfRc == -3, $"expected TF_ENODATASOURCE (-3), got {tfRc}");
        }
        finally
        {
            Marshal.FreeHGlobal(tfBuf);
        }

        Console.WriteLine("MONO_FNA_SMOKE_OK");
        return 0;
    }
}
