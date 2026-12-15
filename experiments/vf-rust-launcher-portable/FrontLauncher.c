#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <strsafe.h>
#include <wchar.h>

static BOOL is_plain_item(const wchar_t *path, BOOL directory)
{
    DWORD attributes = GetFileAttributesW(path);
    return attributes != INVALID_FILE_ATTRIBUTES &&
        !(attributes & FILE_ATTRIBUTE_REPARSE_POINT) &&
        !!(attributes & FILE_ATTRIBUTE_DIRECTORY) == !!directory;
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE previous, PWSTR arguments, int show)
{
    wchar_t application_dir[32768];
    wchar_t executable[32768];
    wchar_t command_line[32768];
    STARTUPINFOW startup = { sizeof(startup) };
    PROCESS_INFORMATION process = { 0 };
    DWORD exit_code = 1;
    BOOL check = wcsstr(arguments, L"--self-check") != NULL;
    DWORD length = GetModuleFileNameW(NULL, application_dir, ARRAYSIZE(application_dir));
    wchar_t *slash = length && length < ARRAYSIZE(application_dir)
        ? wcsrchr(application_dir, L'\\')
        : NULL;

    UNREFERENCED_PARAMETER(instance);
    UNREFERENCED_PARAMETER(previous);
    UNREFERENCED_PARAMETER(show);

    if (slash != NULL) {
        *slash = L'\0';
        BOOL package_dir_valid = is_plain_item(application_dir, TRUE);
        *slash = L'\\';
        size_t directory_prefix = (size_t)(slash + 1 - application_dir);
        if (package_dir_valid &&
            SUCCEEDED(StringCchCopyW(slash + 1, ARRAYSIZE(application_dir) - directory_prefix, L"Programma")) &&
            is_plain_item(application_dir, TRUE) &&
            SUCCEEDED(StringCchPrintfW(executable, ARRAYSIZE(executable),
                L"%ls\\VoiceFollowing.Experimental.exe", application_dir)) &&
            is_plain_item(executable, FALSE) &&
            SUCCEEDED(StringCchPrintfW(command_line, ARRAYSIZE(command_line),
                L"\"%ls\" %ls", executable, arguments)) &&
            CreateProcessW(executable, command_line, NULL, NULL, FALSE, 0,
                NULL, application_dir, &startup, &process)) {
            CloseHandle(process.hThread);
            if (WaitForSingleObject(process.hProcess, INFINITE) == WAIT_OBJECT_0)
                GetExitCodeProcess(process.hProcess, &exit_code);
            CloseHandle(process.hProcess);
            return (int)exit_code;
        }
    }

    if (!check) {
        MessageBoxW(NULL, L"Estrai tutto lo ZIP, poi apri VoiceFollowing.exe accanto alla cartella Programma.",
            L"VoiceFollowing", MB_OK | MB_ICONERROR);
    }
    return 1;
}
