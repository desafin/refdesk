refdesk @VERSION@ for Windows (x86_64)
======================================

A desktop viewer for reading and comparing large technical PDF and Markdown documents side by side.

Starting
  Double-click refdesk.exe. To open a document with it, right-click the file in Explorer and choose
  Open with > refdesk (after the installer) or Choose another app > refdesk.exe.
  Windows may say "Windows protected your PC" the first time: refdesk is not signed.
  Click "More info", then "Run anyway".

Translation model (optional, about 2.5 GB)
  The built-in translation engine needs a model file. Download it with:
    powershell -ExecutionPolicy Bypass -File install-model.ps1
  It goes to %LOCALAPPDATA%\refdesk\models. Ollama or an OpenAI-compatible server also work.

Your data
  Settings: %APPDATA%\refdesk. Sessions, history, marks, translations and models:
  %LOCALAPPDATA%\refdesk. They stay when you delete the program folder or uninstall refdesk.

User guide: https://github.com/desafin/refdesk/blob/v@VERSION@/docs/guide/en/index.md
Releases:   https://github.com/desafin/refdesk/releases
License:    AGPL-3.0-or-later (LICENSE.txt). Third-party software: THIRD-PARTY-NOTICES.md.


refdesk @VERSION@ Windows 판 (x86_64)
=====================================

큰 기술 PDF와 Markdown 문서 여러 개를 나란히 읽고 비교하는 데스크톱 뷰어.

실행
  refdesk.exe 를 두 번 누른다. 문서를 refdesk 로 열려면 탐색기에서 파일을 오른쪽 단추로 누르고
  연결 프로그램 > refdesk(설치 프로그램으로 깔았을 때) 또는 다른 앱 선택 > refdesk.exe 를 고른다.
  처음 실행할 때 "Windows의 PC 보호" 창이 뜰 수 있다. refdesk 에 서명이 없어서다.
  "추가 정보"를 누르고 "실행"을 누른다.

번역 모델 (선택, 약 2.5GB)
  내장 번역 엔진은 모델 파일이 있어야 한다. 이렇게 받는다:
    powershell -ExecutionPolicy Bypass -File install-model.ps1
  %LOCALAPPDATA%\refdesk\models 에 들어간다. Ollama 나 OpenAI 호환 서버도 쓸 수 있다.

사용자 자료
  설정은 %APPDATA%\refdesk, 세션·기록·표시·번역·모델은 %LOCALAPPDATA%\refdesk 에 있다.
  프로그램 폴더를 지우거나 refdesk 를 제거해도 남는다.

사용 안내: https://github.com/desafin/refdesk/blob/v@VERSION@/docs/guide/ko/index.md
릴리스:    https://github.com/desafin/refdesk/releases
라이선스:  AGPL-3.0-or-later (LICENSE.txt). 함께 들어 있는 소프트웨어: THIRD-PARTY-NOTICES.md.
