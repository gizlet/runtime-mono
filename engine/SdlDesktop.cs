using System;
using System.IO;
using System.Runtime.InteropServices;

internal static class SdlDesktop
{
    private const uint Video = 0x20;
    private const int ContextProfileMask = 21; // SDL_GL_CONTEXT_PROFILE_MASK

    [DllImport("libSDL2-2.0.so.0")] private static extern int SDL_InitSubSystem(uint flags);
    [DllImport("libSDL2-2.0.so.0")] private static extern int SDL_GL_SetAttribute(int attr, int value);
    [DllImport("libSDL2-2.0.so.0")] private static extern void SDL_QuitSubSystem(uint flags);
    [DllImport("libSDL2-2.0.so.0")] private static extern IntPtr SDL_GetError();

    [STAThread]
    public static int Main(string[] args)
    {
        if (args.Length == 0) {
            Console.Error.WriteLine("Usage: mono SdlDesktop.exe ASSEMBLY [ARGS...]");
            return 2;
        }
        var target = Path.GetFullPath(args[0]);
        if (!File.Exists(target)) {
            Console.Error.WriteLine("Assembly not found: " + target);
            return 2;
        }
        if (SDL_InitSubSystem(Video) != 0) return Error();
        try {
            if (SDL_GL_SetAttribute(ContextProfileMask, 0) != 0) return Error();
            var rest = new string[args.Length - 1];
            Array.Copy(args, 1, rest, 0, rest.Length);
            // Keep assembly resolution and .config relative to the target, even
            // when this launcher lives on a separate read-only runtime mount.
            var setup = new AppDomainSetup {
                ApplicationBase = Path.GetDirectoryName(target),
                ConfigurationFile = target + ".config"
            };
            var domain = AppDomain.CreateDomain(Path.GetFileName(target), null, setup);
            return domain.ExecuteAssembly(target, rest);
        } finally {
            SDL_QuitSubSystem(Video);
        }
    }

    private static int Error()
    {
        Console.Error.WriteLine("SDL2: " + Marshal.PtrToStringAnsi(SDL_GetError()));
        return 1;
    }
}
