/*
 * SPDX-FileCopyrightText: 2026 Voice Following Project contributors
 * SPDX-License-Identifier: GPL-3.0-only
 *
 * Un assert fallito sotto MSVC in build Debug apre una finestra modale e
 * blocca il processo: senza qualcuno che clicchi, il test non fallisce —
 * resta appeso per sempre. In CI e in esecuzione non interattiva è il modo
 * peggiore di rompersi. Qui gli errori vanno su stderr e il processo muore.
 */
#ifndef VF_TEST_PRELUDE_H
#define VF_TEST_PRELUDE_H

#ifdef _MSC_VER
#include <crtdbg.h>
#include <stdlib.h>

static void vf_test_fail_loudly(void) {
    _CrtSetReportMode(_CRT_ASSERT, _CRTDBG_MODE_FILE);
    _CrtSetReportFile(_CRT_ASSERT, _CRTDBG_FILE_STDERR);
    _CrtSetReportMode(_CRT_ERROR, _CRTDBG_MODE_FILE);
    _CrtSetReportFile(_CRT_ERROR, _CRTDBG_FILE_STDERR);
    _CrtSetReportMode(_CRT_WARN, _CRTDBG_MODE_FILE);
    _CrtSetReportFile(_CRT_WARN, _CRTDBG_FILE_STDERR);
    _set_abort_behavior(0, _WRITE_ABORT_MSG | _CALL_REPORTFAULT);
}
#else
static void vf_test_fail_loudly(void) {}
#endif

#endif
