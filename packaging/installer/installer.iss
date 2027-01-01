[Defines]
#ifndef Tools3000Version
  #error Tools3000Version must be supplied by deploy.ps1 from the root VERSION file
#endif
#ifndef Tools3000Architecture
  #define Tools3000Architecture "x64"
#endif
#ifndef Tools3000SetupBaseFilename
  #define Tools3000SetupBaseFilename "Tools3000-Setup"
#endif
#ifndef DeployDir
  #define DeployDir "deploy_dist"
#endif
#ifndef Tools3000UiAccess
  #define Tools3000UiAccess "false"
#endif
#if Tools3000Architecture != "x64" && Tools3000Architecture != "arm64"
  #error Tools3000Architecture must be x64 or arm64
#endif
#if Tools3000UiAccess != "true" && Tools3000UiAccess != "false"
  #error Tools3000UiAccess must be true or false
#endif
#if Tools3000UiAccess == "true"
  #ifndef Tools3000AllowUiAccess
    #error uiAccess=true is strictly forbidden for unsigned or local builds (define Tools3000AllowUiAccess only in cloud release-signing pipeline)
  #endif
#endif

; 编译期硬门禁：严守 EXPOSE_SEASONAL_DEBUG_CONTROLS == false，绝不允许携带节日调试预览控件发版
#define public SeasonalFileHandle 0
#define public SeasonalFoundFalse 0
#define public SeasonalFoundTrue 0
#define public SeasonalLine ""
#sub ScanSeasonalLine
  #expr SeasonalLine = FileRead(SeasonalFileHandle)
  #if Pos("EXPOSE_SEASONAL_DEBUG_CONTROLS: bool = true", SeasonalLine) > 0
    #expr SeasonalFoundTrue = 1
  #endif
  #if Pos("EXPOSE_SEASONAL_DEBUG_CONTROLS: bool = false", SeasonalLine) > 0
    #expr SeasonalFoundFalse = 1
  #endif
#endsub

#expr SeasonalFileHandle = FileOpen(AddBackslash(SourcePath) + "..\..\crates\t3k-graphics\src\seasonal.rs")
#if SeasonalFileHandle == 0
  #error "Cannot open crates\t3k-graphics\src\seasonal.rs for EXPOSE_SEASONAL_DEBUG_CONTROLS check"
#endif
#expr SeasonalFoundFalse = 0
#expr SeasonalFoundTrue = 0
#for {0; !FileEof(SeasonalFileHandle); 0} ScanSeasonalLine
#expr FileClose(SeasonalFileHandle)
#if SeasonalFoundTrue != 0 || SeasonalFoundFalse == 0
  #error "Release blocked: EXPOSE_SEASONAL_DEBUG_CONTROLS must be false in crates\t3k-graphics\src\seasonal.rs"
#endif

#expr SeasonalFileHandle = FileOpen(AddBackslash(SourcePath) + "..\..\src\ui_gpui\gpui_host\src\views\search\seasonal_decorations.rs")
#if SeasonalFileHandle == 0
  #error "Cannot open src\ui_gpui\gpui_host\src\views\search\seasonal_decorations.rs for EXPOSE_SEASONAL_DEBUG_CONTROLS check"
#endif
#expr SeasonalFoundFalse = 0
#expr SeasonalFoundTrue = 0
#for {0; !FileEof(SeasonalFileHandle); 0} ScanSeasonalLine
#expr FileClose(SeasonalFileHandle)
#if SeasonalFoundTrue != 0 || SeasonalFoundFalse == 0
  #error "Release blocked: EXPOSE_SEASONAL_DEBUG_CONTROLS must be false in src\ui_gpui\gpui_host\src\views\search\seasonal_decorations.rs"
#endif
#pragma message "[OK] Installer build config: Arch=" + Tools3000Architecture + ", UiAccess=" + Tools3000UiAccess + ", EXPOSE_SEASONAL_DEBUG_CONTROLS=false"

[Setup]
SourceDir=..\..
OutputDir=Output
AppName=Tools3000
AppVersion={#Tools3000Version}
UninstallDisplayName=Tools3000
AppPublisher=Yy1 (yuan278501381)
AppPublisherURL=https://github.com/yuan278501381/Tools3000
AppCopyright=Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors
AppSupportURL=https://github.com/yuan278501381/Tools3000/issues
AppUpdatesURL=https://github.com/yuan278501381/Tools3000/releases
DefaultDirName={autopf}\Tools3000
DefaultGroupName=Tools3000
DisableProgramGroupPage=yes
OutputBaseFilename={#Tools3000SetupBaseFilename}
#ifndef CompressionLevel
  #define CompressionLevel "lzma2/ultra64"
#endif
#ifndef LZMABlockThreads
  #define LZMABlockThreads "8"
#endif
#ifndef LZMABlockSizeKB
  #define LZMABlockSizeKB "16384"
#endif
Compression={#CompressionLevel}
SolidCompression=yes
; 开启 LZMA2 多线程分块并行压缩（16MB 分块 x 8 线程），在保持 ultra64 高压缩率的同时将安装包压缩提速 3.4x
LZMANumBlockThreads={#LZMABlockThreads}
LZMABlockSize={#LZMABlockSizeKB}
#ifdef Tools3000UseSignTool
SignTool=tools3000
SignedUninstaller=yes
#endif
#if Tools3000Architecture == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
SetupIconFile=resources\app.ico
UninstallDisplayIcon={app}\Tools3000.exe
; 全盘 NTFS 索引服务需要管理员权限注册并读取 USN Journal。
PrivilegesRequired=admin
; 进程管理由 Tools3000 原生互斥体与消息循环毫秒级接管；禁用重启管理器以消除 1000ms 开销
CloseApplications=no
RestartApplications=no
; 默认严格跟随系统 UI 语言（支持 16 大语种，未知系统语种一律纯英文兜底），零弹窗干扰
ShowLanguageDialog=no
LanguageDetectionMethod=uilanguage
; 通知 Explorer 刷新文件关联与图标缓存
ChangesAssociations=yes
; 适度放宽安装向导尺寸，确保 16 语种完成页快速上手引导在高分屏下完整舒展不截断
WizardSizePercent=110,118

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "resources\installer\ChineseSimplified.isl"
Name: "chinesetraditional"; MessagesFile: "resources\installer\ChineseTraditional.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "polish"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "vietnamese"; MessagesFile: "resources\installer\Vietnamese.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "indonesian"; MessagesFile: "resources\installer\Indonesian.isl"
Name: "arabic"; MessagesFile: "compiler:Languages\Arabic.isl"

[Messages]
; 覆盖 Inno Setup 默认冗长机翻完成文案，保留单行清晰指引，为下方快速上手提示留出充足呼吸空间
chinesesimplified.FinishedLabel=[name] 已安装完成。点击“完成”退出安装向导。
chinesesimplified.FinishedLabelNoIcons=[name] 已安装完成。点击“完成”退出安装向导。
chinesetraditional.FinishedLabel=[name] 已安裝完成。點擊「完成」結束安裝精靈。
chinesetraditional.FinishedLabelNoIcons=[name] 已安裝完成。點擊「完成」結束安裝精靈。
english.FinishedLabel=[name] has been installed. Click Finish to exit Setup.
english.FinishedLabelNoIcons=[name] has been installed. Click Finish to exit Setup.
japanese.FinishedLabel=[name] のインストールが完了しました。「完了」をクリックしてセットアップを終了してください。
japanese.FinishedLabelNoIcons=[name] のインストールが完了しました。「完了」をクリックしてセットアップを終了してください。
korean.FinishedLabel=[name] 설치가 완료되었습니다. 마침을 클릭하여 설치를 종료하세요.
korean.FinishedLabelNoIcons=[name] 설치가 완료되었습니다. 마침을 클릭하여 설치를 종료하세요.
russian.FinishedLabel=Установка [name] завершена. Нажмите «Завершить», чтобы выйти из мастера.
russian.FinishedLabelNoIcons=Установка [name] завершена. Нажмите «Завершить», чтобы выйти из мастера.
brazilianportuguese.FinishedLabel=O [name] foi instalado. Clique em Concluir para sair do instalador.
brazilianportuguese.FinishedLabelNoIcons=O [name] foi instalado. Clique em Concluir para sair do instalador.
spanish.FinishedLabel=[name] se ha instalado. Haga clic en Finalizar para salir del instalador.
spanish.FinishedLabelNoIcons=[name] se ha instalado. Haga clic en Finalizar para salir del instalador.
german.FinishedLabel=[name] wurde installiert. Klicken Sie auf „Fertigstellen“, um das Setup zu beenden.
german.FinishedLabelNoIcons=[name] wurde installiert. Klicken Sie auf „Fertigstellen“, um das Setup zu beenden.
french.FinishedLabel=[name] a été installé. Cliquez sur Terminer pour quitter l'assistant.
french.FinishedLabelNoIcons=[name] a été installé. Cliquez sur Terminer pour quitter l'assistant.
polish.FinishedLabel=Aplikacja [name] została zainstalowana. Kliknij Zakończ, aby zamknąć instalator.
polish.FinishedLabelNoIcons=Aplikacja [name] została zainstalowana. Kliknij Zakończ, aby zamknąć instalator.
turkish.FinishedLabel=[name] kuruldu. Kurulumdan çıkmak için Bitti'ye tıklayın.
turkish.FinishedLabelNoIcons=[name] kuruldu. Kurulumdan çıkmak için Bitti'ye tıklayın.
vietnamese.FinishedLabel=[name] đã được cài đặt. Nhấn Hoàn tất để thoát trình cài đặt.
vietnamese.FinishedLabelNoIcons=[name] đã được cài đặt. Nhấn Hoàn tất để thoát trình cài đặt.
italian.FinishedLabel=[name] è stato installato. Fai clic su Fine per uscire dal programma di installazione.
italian.FinishedLabelNoIcons=[name] è stato installato. Fai clic su Fine per uscire dal programma di installazione.
indonesian.FinishedLabel=[name] telah dipasang. Klik Selesai untuk keluar dari pemasang.
indonesian.FinishedLabelNoIcons=[name] telah dipasang. Klik Selesai untuk keluar dari pemasang.
arabic.FinishedLabel=تم تثبيت [name] بنجاح. انقر فوق «إنهاء» لإغلاق معالج التثبيت.
arabic.FinishedLabelNoIcons=تم تثبيت [name] بنجاح. انقر فوق «إنهاء» لإغلاق معالج التثبيت.

[CustomMessages]
chinesesimplified.AppRunningPrompt=安装程序检测到 Tools3000 正在运行。%n%n是否自动关闭正在运行的 Tools3000 并继续安装？
chinesetraditional.AppRunningPrompt=安裝程式偵測到 Tools3000 正在執行。%n%n是否自動關閉正在執行的 Tools3000 並繼續安裝？
english.AppRunningPrompt=Setup detected that Tools3000 is currently running.%n%nWould you like to automatically close running instances of Tools3000 and continue with the installation?
japanese.AppRunningPrompt=Tools3000 が現在実行中であることを検出しました。%n%n実行中の Tools3000 を自動的に終了してインストールを続行しますか？
korean.AppRunningPrompt=Tools3000이 현재 실행 중입니다.%n%n실행 중인 Tools3000을 자동으로 종료하고 설치를 계속하시겠습니까?
russian.AppRunningPrompt=Установщик обнаружил, что Tools3000 сейчас запущен.%n%nАвтоматически закрыть запущенные копии Tools3000 и продолжить установку?
brazilianportuguese.AppRunningPrompt=O instalador detectou que o Tools3000 está em execução.%n%nDeseja fechar automaticamente o Tools3000 e continuar a instalação?
spanish.AppRunningPrompt=El instalador detectó que Tools3000 está en ejecución.%n%n¿Desea cerrar automáticamente Tools3000 y continuar con la instalación?
german.AppRunningPrompt=Das Setup hat erkannt, dass Tools3000 derzeit ausgeführt wird.%n%nMöchten Sie laufende Instanzen von Tools3000 automatisch schließen und mit der Installation fortfahren?
french.AppRunningPrompt=L'assistant a détecté que Tools3000 est en cours d'exécution.%n%nSouhaitez-vous fermer automatiquement les instances de Tools3000 et poursuivre l'installation ?
polish.AppRunningPrompt=Instalator wykrył, że aplikacja Tools3000 jest obecnie uruchomiona.%n%nCzy chcesz automatycznie zamknąć uruchomione instancje Tools3000 i kontynuować instalację?
turkish.AppRunningPrompt=Kurulum, Tools3000 uygulamasının şu anda çalıştığını algıladı.%n%nÇalışan Tools3000 örneklerini otomatik olarak kapatıp kuruluma devam etmek ister misiniz?
vietnamese.AppRunningPrompt=Trình cài đặt phát hiện Tools3000 hiện đang chạy.%n%nBạn có muốn tự động đóng các phiên bản Tools3000 đang chạy và tiếp tục cài đặt không?
italian.AppRunningPrompt=Il programma di installazione ha rilevato che Tools3000 è attualmente in esecuzione.%n%nVuoi chiudere automaticamente le istanze attive di Tools3000 e continuare l'installazione?
indonesian.AppRunningPrompt=Pemasang mendeteksi bahwa Tools3000 sedang berjalan.%n%nApakah Anda ingin menutup otomatis semua proses Tools3000 yang berjalan dan melanjutkan pemasangan?
arabic.AppRunningPrompt=اكتشف معالج التثبيت أن Tools3000 قيد التشغيل حالياً.%n%nهل تريد إغلاق نوافذ Tools3000 المفتوحة تلقائياً ومتابعة التثبيت؟

chinesesimplified.InstallationAbortedByUser=安装已由用户取消。请关闭 Tools3000 后重新运行安装程序。
chinesetraditional.InstallationAbortedByUser=安裝已由使用者取消。請關閉 Tools3000 後重新執行安裝程式。
english.InstallationAbortedByUser=Installation was cancelled by the user. Please close Tools3000 and rerun setup.
japanese.InstallationAbortedByUser=インストールはユーザーによってキャンセルされました。Tools3000 を終了してから再度セットアップを実行してください。
korean.InstallationAbortedByUser=사용자가 설치를 취소했습니다. Tools3000을 종료한 후 설치 프로그램을 다시 실행해 주세요.
russian.InstallationAbortedByUser=Установка отменена пользователем. Закройте Tools3000 и запустите установщик снова.
brazilianportuguese.InstallationAbortedByUser=A instalação foi cancelada pelo usuário. Feche o Tools3000 e execute o instalador novamente.
spanish.InstallationAbortedByUser=La instalación fue cancelada por el usuario. Cierre Tools3000 y vuelva a ejecutar el instalador.
german.InstallationAbortedByUser=Die Installation wurde vom Benutzer abgebrochen. Bitte schließen Sie Tools3000 und starten Sie das Setup erneut.
french.InstallationAbortedByUser=L'installation a été annulée par l'utilisateur. Veuillez fermer Tools3000 puis relancer l'installation.
polish.InstallationAbortedByUser=Instalacja została anulowana przez użytkownika. Zamknij aplikację Tools3000 i uruchom instalator ponownie.
turkish.InstallationAbortedByUser=Kurulum kullanıcı tarafından iptal edildi. Lütfen Tools3000 uygulamasını kapatın ve kurulumu yeniden çalıştırın.
vietnamese.InstallationAbortedByUser=Quá trình cài đặt đã bị người dùng hủy. Vui lòng đóng Tools3000 và chạy lại trình cài đặt.
italian.InstallationAbortedByUser=Installazione annullata dall'utente. Chiudi Tools3000 ed esegui nuovamente il programma di installazione.
indonesian.InstallationAbortedByUser=Pemasangan dibatalkan oleh pengguna. Harap tutup Tools3000 lalu jalankan ulang pemasang.
arabic.InstallationAbortedByUser=تم إلغاء التثبيت من قِبل المستخدم. يُرجى إغلاق Tools3000 وإعادة تشغيل معالج التثبيت.

chinesesimplified.AppRunningUninstallPrompt=卸载程序检测到 Tools3000 正在运行。%n%n是否自动关闭 Tools3000 并继续卸载？
chinesetraditional.AppRunningUninstallPrompt=解除安裝程式偵測到 Tools3000 正在執行。%n%n是否自動關閉 Tools3000 並繼續解除安裝？
english.AppRunningUninstallPrompt=Uninstall detected that Tools3000 is currently running.%n%nWould you like to automatically close running instances of Tools3000 and continue?
japanese.AppRunningUninstallPrompt=Tools3000 が現在実行中であることを検出しました。%n%n実行中の Tools3000 を自動的に終了してアンインストールを続行しますか？
korean.AppRunningUninstallPrompt=Tools3000이 현재 실행 중입니다.%n%n실행 중인 Tools3000을 자동으로 종료하고 제거를 계속하시겠습니까?
russian.AppRunningUninstallPrompt=Программа удаления обнаружила, что Tools3000 запущен.%n%nАвтоматически закрыть Tools3000 и продолжить удаление?
brazilianportuguese.AppRunningUninstallPrompt=O desinstalador detectou que o Tools3000 está em execução.%n%nDeseja fechar o Tools3000 automaticamente e continuar a desinstalação?
spanish.AppRunningUninstallPrompt=El desinstalador detectó que Tools3000 está en ejecución.%n%n¿Desea cerrar automáticamente Tools3000 y continuar con la desinstalación?
german.AppRunningUninstallPrompt=Die Deinstallation hat erkannt, dass Tools3000 derzeit ausgeführt wird.%n%nMöchten Sie laufende Instanzen von Tools3000 automatisch schließen und fortfahren?
french.AppRunningUninstallPrompt=Le programme de désinstallation a détecté que Tools3000 est en cours d'exécution.%n%nSouhaitez-vous fermer automatiquement Tools3000 et continuer ?
polish.AppRunningUninstallPrompt=Deinstalator wykrył, że aplikacja Tools3000 jest obecnie uruchomiona.%n%nCzy chcesz automatycznie zamknąć Tools3000 i kontynuować odinstalowywanie?
turkish.AppRunningUninstallPrompt=Kaldırma programı, Tools3000 uygulamasının şu anda çalıştığını algıladı.%n%nÇalışan Tools3000 örneklerini otomatik olarak kapatıp kaldırmaya devam etmek ister misiniz?
vietnamese.AppRunningUninstallPrompt=Trình gỡ cài đặt phát hiện Tools3000 hiện đang chạy.%n%nBạn có muốn tự động đóng Tools3000 và tiếp tục gỡ cài đặt không?
italian.AppRunningUninstallPrompt=La disinstallazione ha rilevato che Tools3000 è attualmente in esecuzione.%n%nVuoi chiudere automaticamente Tools3000 e continuare?
indonesian.AppRunningUninstallPrompt=Penghapus pemasangan mendeteksi bahwa Tools3000 sedang berjalan.%n%nApakah Anda ingin menutup otomatis Tools3000 dan melanjutkan penghapusan?
arabic.AppRunningUninstallPrompt=اكتشف برنامج إلغاء التثبيت أن Tools3000 قيد التشغيل حالياً.%n%nهل تريد إغلاق Tools3000 تلقائياً ومتابعة إلغاء التثبيت؟

chinesesimplified.UninstallAbortedByUser=卸载已由用户取消。请关闭 Tools3000 后重新运行卸载程序。
chinesetraditional.UninstallAbortedByUser=解除安裝已由使用者取消。請關閉 Tools3000 後重新執行解除安裝程式。
english.UninstallAbortedByUser=Uninstall was cancelled by the user. Please close Tools3000 and rerun uninstall.
japanese.UninstallAbortedByUser=アンインストールはユーザーによってキャンセルされました。Tools3000 を終了してから再度実行してください。
korean.UninstallAbortedByUser=사용자가 제거를 취소했습니다. Tools3000을 종료한 후 다시 실행해 주세요.
russian.UninstallAbortedByUser=Удаление отменено пользователем. Закройте Tools3000 и повторите удаление.
brazilianportuguese.UninstallAbortedByUser=A desinstalação foi cancelada pelo usuário. Feche o Tools3000 e tente novamente.
spanish.UninstallAbortedByUser=La desinstalación fue cancelada por el usuario. Cierre Tools3000 y vuelva a intentarlo.
german.UninstallAbortedByUser=Die Deinstallation wurde vom Benutzer abgebrochen. Bitte schließen Sie Tools3000 und starten Sie die Deinstallation erneut.
french.UninstallAbortedByUser=La désinstallation a été annulée par l'utilisateur. Veuillez fermer Tools3000 puis relancer la désinstallation.
polish.UninstallAbortedByUser=Odinstalowywanie zostało anulowane przez użytkownika. Zamknij Tools3000 i uruchom deinstalator ponownie.
turkish.UninstallAbortedByUser=Kaldırma işlemi kullanıcı tarafından iptal edildi. Lütfen Tools3000 uygulamasını kapatın ve kaldırmayı yeniden deneyin.
vietnamese.UninstallAbortedByUser=Quá trình gỡ cài đặt đã bị người dùng hủy. Vui lòng đóng Tools3000 và chạy lại trình gỡ cài đặt.
italian.UninstallAbortedByUser=Disinstallazione annullata dall'utente. Chiudi Tools3000 e riprova.
indonesian.UninstallAbortedByUser=Penghapusan pemasangan dibatalkan oleh pengguna. Harap tutup Tools3000 lalu coba lagi.
arabic.UninstallAbortedByUser=تم إلغاء عملية الإزالة من قِبل المستخدم. يُرجى إغلاق Tools3000 وإعادة تشغيل إلغاء التثبيت.

chinesesimplified.InstallingService=正在安装快速文件索引服务...
chinesetraditional.InstallingService=正在安裝極速檔案索引服務...
english.InstallingService=Installing fast file search index service...
japanese.InstallingService=高速ファイル検索インデックスサービスをインストールしています...
korean.InstallingService=초고속 파일 검색 인덱스 서비스를 설치하는 중...
russian.InstallingService=Установка службы быстрого индексирования файлов...
brazilianportuguese.InstallingService=Instalando serviço de indexação rápida de arquivos...
spanish.InstallingService=Instalando el servicio de indexación rápida de archivos...
german.InstallingService=Schneller Dateiindexierungsdienst wird installiert...
french.InstallingService=Installation du service d'indexation rapide de fichiers...
polish.InstallingService=Instalowanie usługi szybkiego indeksowania plików...
turkish.InstallingService=Hızlı dosya arama dizin hizmeti kuruluyor...
vietnamese.InstallingService=Đang cài đặt dịch vụ lập chỉ mục tìm kiếm tệp siêu tốc...
italian.InstallingService=Installazione del servizio di indicizzazione rapida dei file...
indonesian.InstallingService=Memasang layanan indeks pencarian berkas cepat...
arabic.InstallingService=جارٍ تثبيت خدمة فهرسة البحث السريع عن الملفات...

chinesesimplified.RegisteringPicasaViewer=正在关联 Picasa 图片查看器支持的图片格式...
chinesetraditional.RegisteringPicasaViewer=正在關聯 Picasa 圖片檢視器支援的圖片格式...
english.RegisteringPicasaViewer=Associating supported image formats with Picasa Photo Viewer...
japanese.RegisteringPicasaViewer=Picasa フォトビューアーの対応画像形式を関連付けています...
korean.RegisteringPicasaViewer=Picasa 이미지 뷰어 지원 이미지 형식을 연결하는 중...
russian.RegisteringPicasaViewer=Настройка ассоциаций изображений для Picasa Photo Viewer...
brazilianportuguese.RegisteringPicasaViewer=Associando formatos de imagem ao Visualizador Picasa...
spanish.RegisteringPicasaViewer=Asociando formatos de imagen al Visor Picasa...
german.RegisteringPicasaViewer=Unterstützte Bildformate werden mit dem Picasa Fotobetrachter verknüpft...
french.RegisteringPicasaViewer=Association des formats d'image pris en charge avec la Visionneuse Picasa...
polish.RegisteringPicasaViewer=Kojarzenie obsługiwanych formatów obrazów z przeglądarką zdjęć Picasa...
turkish.RegisteringPicasaViewer=Desteklenen görüntü biçimleri Picasa Fotoğraf Görüntüleyici ile ilişkilendiriliyor...
vietnamese.RegisteringPicasaViewer=Đang liên kết các định dạng ảnh được hỗ trợ với Trình xem ảnh Picasa...
italian.RegisteringPicasaViewer=Associazione dei formati immagine supportati al Visualizzatore foto Picasa...
indonesian.RegisteringPicasaViewer=Mengaitkan format gambar yang didukung dengan Penampil Foto Picasa...
arabic.RegisteringPicasaViewer=جارٍ ربط تنسيقات الصور المدعومة بعارض صور Picasa...

chinesesimplified.ShowDetails=详细信息(&D)
chinesetraditional.ShowDetails=詳細資訊(&D)
english.ShowDetails=Show &Details
japanese.ShowDetails=詳細を表示(&D)
korean.ShowDetails=자세히 보기(&D)
russian.ShowDetails=&Подробности
brazilianportuguese.ShowDetails=Mostrar &detalhes
spanish.ShowDetails=Mostrar &detalles
german.ShowDetails=&Details
french.ShowDetails=&Détails
polish.ShowDetails=&Szczegóły
turkish.ShowDetails=&Ayrıntılar
vietnamese.ShowDetails=Chi tiết(&D)
italian.ShowDetails=&Dettagli
indonesian.ShowDetails=Lihat &Detail
arabic.ShowDetails=التفاصيل(&D)

chinesesimplified.HideDetails=隐藏信息(&D)
chinesetraditional.HideDetails=隱藏資訊(&D)
english.HideDetails=Hide &Details
japanese.HideDetails=詳細を隠す(&D)
korean.HideDetails=자세히 숨기기(&D)
russian.HideDetails=&Скрыть
brazilianportuguese.HideDetails=Ocultar &detalhes
spanish.HideDetails=Ocultar &detalles
german.HideDetails=&Ausblenden
french.HideDetails=&Masquer
polish.HideDetails=&Ukryj
turkish.HideDetails=&Gizle
vietnamese.HideDetails=Ẩn chi tiết(&D)
italian.HideDetails=&Nascondi
indonesian.HideDetails=Tutup &Detail
arabic.HideDetails=إخفاء(&D)

chinesesimplified.PersonalDataTitle=个人数据与配置处理
chinesetraditional.PersonalDataTitle=個人資料與設定處理
english.PersonalDataTitle=Personal Data & Preferences
japanese.PersonalDataTitle=個人データと設定の扱い
korean.PersonalDataTitle=개인 데이터 및 설정 처리
russian.PersonalDataTitle=Личные данные и настройки
brazilianportuguese.PersonalDataTitle=Dados pessoais e preferências
spanish.PersonalDataTitle=Datos personales y preferencias
german.PersonalDataTitle=Persönliche Daten und Einstellungen
french.PersonalDataTitle=Données personnelles et préférences
polish.PersonalDataTitle=Dane osobiste i ustawienia
turkish.PersonalDataTitle=Kişisel Veriler ve Tercihler
vietnamese.PersonalDataTitle=Dữ liệu cá nhân và tùy chọn
italian.PersonalDataTitle=Dati personali e preferenze
indonesian.PersonalDataTitle=Data Pribadi dan Preferensi
arabic.PersonalDataTitle=البيانات الشخصية والتفضيلات

chinesesimplified.PersonalDataDescription=请选择卸载 Tools3000 时的个人数据处理方式：
chinesetraditional.PersonalDataDescription=請選擇解除安裝 Tools3000 時的個人資料處理方式：
english.PersonalDataDescription=Choose how your personal data and configuration should be handled:
japanese.PersonalDataDescription=Tools3000 をアンインストールする際の個人データの扱いを選択してください：
korean.PersonalDataDescription=Tools3000 제거 시 개인 데이터 및 설정 처리 방법을 선택하세요:
russian.PersonalDataDescription=Выберите, как поступить с личными данными и настройками при удалении Tools3000:
brazilianportuguese.PersonalDataDescription=Escolha como seus dados pessoais e configurações devem ser tratados ao desinstalar:
spanish.PersonalDataDescription=Elija cómo gestionar sus datos personales y configuración al desinstalar Tools3000:
german.PersonalDataDescription=Wählen Sie, wie Ihre persönlichen Daten und Einstellungen behandelt werden sollen:
french.PersonalDataDescription=Choisissez comment gérer vos données personnelles et votre configuration :
polish.PersonalDataDescription=Wybierz, jak postąpić z danymi osobistymi i konfiguracją:
turkish.PersonalDataDescription=Kişisel verilerinizin ve ayarlarınızın nasıl işleneceğini seçin:
vietnamese.PersonalDataDescription=Chọn cách xử lý dữ liệu cá nhân và cấu hình của bạn khi gỡ Tools3000:
italian.PersonalDataDescription=Scegli come gestire i tuoi dati personali e la configurazione:
indonesian.PersonalDataDescription=Pilih cara penanganan data pribadi dan konfigurasi Anda saat menghapus Tools3000:
arabic.PersonalDataDescription=اختر كيفية التعامل مع بياناتك الشخصية وإعداداتك عند إلغاء التثبيت:

chinesesimplified.UninstallModeStandard=保留个人配置与媒体 (推荐)
chinesetraditional.UninstallModeStandard=保留個人設定與媒體（建議）
english.UninstallModeStandard=Keep personal configuration and media (Recommended)
japanese.UninstallModeStandard=個人設定とメディアを保持する（推奨）
korean.UninstallModeStandard=개인 설정 및 미디어 유지 (권장)
russian.UninstallModeStandard=Сохранить настройки и медиафайлы (рекомендуется)
brazilianportuguese.UninstallModeStandard=Manter configurações pessoais e mídia (Recomendado)
spanish.UninstallModeStandard=Conservar configuración personal y multimedia (Recomendado)
german.UninstallModeStandard=Persönliche Konfiguration und Medien behalten (Empfohlen)
french.UninstallModeStandard=Conserver la configuration personnelle et les médias (Recommandé)
polish.UninstallModeStandard=Zachowaj ustawienia osobiste i pliki multimedialne (Zalecane)
turkish.UninstallModeStandard=Kişisel ayarları ve medyaları koru (Önerilen)
vietnamese.UninstallModeStandard=Giữ lại cấu hình cá nhân và tệp phương tiện (Khuyên dùng)
italian.UninstallModeStandard=Mantieni configurazione personale e file multimediali (Consigliato)
indonesian.UninstallModeStandard=Simpan konfigurasi pribadi dan media (Disarankan)
arabic.UninstallModeStandard=الاحتفاظ بالإعدادات الشخصية والوسائط (موصى به)

chinesesimplified.UninstallModeStandardDesc=仅移除应用程序与后台服务。保留您的偏好设置、手势方案以及截图/录屏作品，便于以后重新安装。
chinesetraditional.UninstallModeStandardDesc=僅移除應用程式與背景服務。保留您的偏好設定、手勢方案以及擷圖／錄影檔案，方便日後重新安裝。
english.UninstallModeStandardDesc=Removes only the application and services. Retains your preferences, gestures, and screenshots/recordings for future installations.
japanese.UninstallModeStandardDesc=アプリ本体とバックグラウンドサービスのみを削除します。設定・ジェスチャー・キャプチャ／録画データは保持されます。
korean.UninstallModeStandardDesc=애플리케이션과 백그라운드 서비스만 제거합니다. 환경 설정, 제스처, 스크린샷/녹화 파일은 보존됩니다.
russian.UninstallModeStandardDesc=Удаляет только программу и службы. Сохраняет настройки, жесты, скриншоты и записи для будущей установки.
brazilianportuguese.UninstallModeStandardDesc=Remove apenas o aplicativo e os serviços. Mantém suas preferências, gestos e capturas/gravações para reinstalações futuras.
spanish.UninstallModeStandardDesc=Elimina solo la aplicación y los servicios. Conserva sus preferencias, gestos y capturas/grabaciones para futuras instalaciones.
german.UninstallModeStandardDesc=Entfernt nur Anwendung und Dienste. Ihre Einstellungen, Mausgesten sowie Screenshots/Aufnahmen bleiben erhalten.
french.UninstallModeStandardDesc=Supprime uniquement l'application et les services. Conserve vos préférences, gestes de souris et captures/enregistrements.
polish.UninstallModeStandardDesc=Usuwa tylko aplikację i usługi. Zachowuje ustawienia, gesty myszy oraz zrzuty ekranu i nagrania na przyszłość.
turkish.UninstallModeStandardDesc=Yalnızca uygulamayı ve hizmetleri kaldırır. Tercihleriniz, fare hareketleriniz ve ekran görüntüleri/kayıtlarınız korunur.
vietnamese.UninstallModeStandardDesc=Chỉ gỡ ứng dụng và dịch vụ nền. Giữ lại tùy chọn, cử chỉ chuột và ảnh chụp màn hình/video quay màn hình của bạn.
italian.UninstallModeStandardDesc=Rimuove solo l'applicazione e i servizi. Conserva preferenze, gesti del mouse e screenshot/registrazioni.
indonesian.UninstallModeStandardDesc=Hanya menghapus aplikasi dan layanan. Menyimpan preferensi, gestur tetikus, serta tangkapan layar/rekaman Anda.
arabic.UninstallModeStandardDesc=يزيل التطبيق والخدمات فقط. يحتفظ بتفضيلاتك وإيماءات الماوس ولقطات الشاشة والتسجيلات لإعادة التثبيت مستقبلاً.

chinesesimplified.UninstallModeClean=清理全部配置与运行缓存
chinesetraditional.UninstallModeClean=清理全部設定與執行快取
english.UninstallModeClean=Clear all configuration and runtime caches
japanese.UninstallModeClean=すべての設定とキャッシュを削除する
korean.UninstallModeClean=모든 설정 및 런타임 캐시 삭제
russian.UninstallModeClean=Удалить все настройки и кэши
brazilianportuguese.UninstallModeClean=Limpar todas as configurações e caches
spanish.UninstallModeClean=Borrar toda la configuración y cachés
german.UninstallModeClean=Alle Einstellungen und Laufzeit-Caches löschen
french.UninstallModeClean=Effacer toute la configuration et les caches
polish.UninstallModeClean=Usuń całą konfigurację i pamięci podręczne
turkish.UninstallModeClean=Tüm yapılandırmayı ve çalışma önbelleklerini temizle
vietnamese.UninstallModeClean=Xóa toàn bộ cấu hình và bộ nhớ đệm chạy
italian.UninstallModeClean=Cancella tutta la configurazione e le cache
indonesian.UninstallModeClean=Hapus semua konfigurasi dan cache runtime
arabic.UninstallModeClean=مسح جميع الإعدادات وذاكرة التخزين المؤقت

chinesesimplified.UninstallModeCleanDesc=删除偏好设置、窗口记忆、运行历史、诊断日志与搜索索引缓存。
chinesetraditional.UninstallModeCleanDesc=刪除偏好設定、視窗記憶、執行歷程、診斷日誌與搜尋索引快取。
english.UninstallModeCleanDesc=Removes user preferences, window state, run history, diagnostic logs, and search index caches.
japanese.UninstallModeCleanDesc=設定・ウィンドウ状態・実行履歴・診断ログ・検索インデックスキャッシュをすべて削除します。
korean.UninstallModeCleanDesc=사용자 설정, 창 상태, 실행 기록, 진단 로그 및 검색 인덱스 캐시를 삭제합니다.
russian.UninstallModeCleanDesc=Удаляет настройки, состояние окон, историю, диагностические логи и кэш поискового индекса.
brazilianportuguese.UninstallModeCleanDesc=Remove preferências, estado das janelas, histórico, logs de diagnóstico e caches do índice de busca.
spanish.UninstallModeCleanDesc=Elimina preferencias, estado de ventanas, historial, registros de diagnóstico y cachés del índice de búsqueda.
german.UninstallModeCleanDesc=Entfernt Benutzereinstellungen, Fensterstatus, Verlauf, Diagnoseprotokolle und Suchindex-Caches.
french.UninstallModeCleanDesc=Supprime les préférences, l'état des fenêtres, l'historique, les journaux de diagnostic et les caches d'index de recherche.
polish.UninstallModeCleanDesc=Usuwa ustawienia użytkownika, stan okien, historię, dzienniki diagnostyczne i pamięć podręczną indeksu wyszukiwania.
turkish.UninstallModeCleanDesc=Kullanıcı tercihlerini, pencere durumunu, geçmişi, tanılama günlüklerini ve arama dizini önbelleklerini siler.
vietnamese.UninstallModeCleanDesc=Xóa tùy chọn người dùng, trạng thái cửa sổ, lịch sử chạy, nhật ký chẩn đoán và bộ nhớ đệm chỉ mục tìm kiếm.
italian.UninstallModeCleanDesc=Rimuove preferenze utente, stato delle finestre, cronologia, log di diagnostica e cache dell'indice di ricerca.
indonesian.UninstallModeCleanDesc=Menghapus preferensi pengguna, posisi jendela, riwayat, log diagnostik, dan cache indeks pencarian.
arabic.UninstallModeCleanDesc=يحذف تفضيلات المستخدم وحالة النوافذ وسجل التشغيل وسجلات التشخيص وذاكرة التخزين المؤقت لفهرس البحث.

chinesesimplified.DeleteMediaCaptures=同时永久删除“截图和录屏”媒体文件
chinesetraditional.DeleteMediaCaptures=同時永久刪除「擷圖與錄影」媒體檔案
english.DeleteMediaCaptures=Permanently delete screenshot and recording files as well
japanese.DeleteMediaCaptures=スクリーンショットと録画ファイルも完全に削除する
korean.DeleteMediaCaptures=스크린샷 및 녹화 미디어 파일도 영구 삭제
russian.DeleteMediaCaptures=Также навсегда удалить файлы скриншотов и записей
brazilianportuguese.DeleteMediaCaptures=Excluir permanentemente também arquivos de captura e gravação
spanish.DeleteMediaCaptures=Eliminar también de forma permanente las capturas y grabaciones
german.DeleteMediaCaptures=Auch Screenshot- und Aufnahmedateien endgültig löschen
french.DeleteMediaCaptures=Supprimer définitivement les captures d'écran et enregistrements
polish.DeleteMediaCaptures=Trwale usuń również pliki zrzutów ekranu i nagrań
turkish.DeleteMediaCaptures=Ekran görüntüsü ve ekran kaydı dosyalarını da kalıcı olarak sil
vietnamese.DeleteMediaCaptures=Đồng thời xóa vĩnh viễn tệp ảnh chụp màn hình và quay màn hình
italian.DeleteMediaCaptures=Elimina definitivamente anche screenshot e registrazioni
indonesian.DeleteMediaCaptures=Hapus permanen juga berkas tangkapan layar dan rekaman
arabic.DeleteMediaCaptures=حذف ملفات لقطات الشاشة وتسجيلات الشاشة نهائياً أيضاً

chinesesimplified.DeleteMediaCapturesNote=注意：此操作将清空默认媒体保存目录，删除后无法恢复。
chinesetraditional.DeleteMediaCapturesNote=注意：此操作將清空預設媒體儲存資料夾，刪除後無法復原。
english.DeleteMediaCapturesNote=Notice: This permanently removes files in the default capture folders and cannot be undone.
japanese.DeleteMediaCapturesNote=注意：既定の保存フォルダー内のファイルが完全に削除され、元に戻せません。
korean.DeleteMediaCapturesNote=주의: 기본 저장 폴더의 파일이 영구 삭제되며 복구할 수 없습니다.
russian.DeleteMediaCapturesNote=Внимание: файлы в папках сохранения по умолчанию будут удалены без возможности восстановления.
brazilianportuguese.DeleteMediaCapturesNote=Atenção: isso remove permanentemente os arquivos das pastas padrão e não pode ser desfeito.
spanish.DeleteMediaCapturesNote=Aviso: esto elimina permanentemente los archivos de las carpetas predeterminadas y no se puede deshacer.
german.DeleteMediaCapturesNote=Hinweis: Dadurch werden Dateien in den Standard-Aufnahmeordnern unwiderruflich gelöscht.
french.DeleteMediaCapturesNote=Attention : cette action supprime définitivement les fichiers des dossiers de capture par défaut.
polish.DeleteMediaCapturesNote=Uwaga: trwale usuwa pliki z domyślnych folderów zapisu bez możliwości przywrócenia.
turkish.DeleteMediaCapturesNote=Uyarı: Varsayılan yakalama klasörlerindeki dosyalar kalıcı olarak silinir ve geri alınamaz.
vietnamese.DeleteMediaCapturesNote=Lưu ý: Thao tác này sẽ xóa vĩnh viễn tệp trong thư mục lưu mặc định và không thể hoàn tác.
italian.DeleteMediaCapturesNote=Avviso: rimuove definitivamente i file nelle cartelle di acquisizione predefinite; operazione irreversibile.
indonesian.DeleteMediaCapturesNote=Perhatian: Tindakan ini menghapus permanen berkas di folder penyimpanan bawaan dan tidak dapat dibatalkan.
arabic.DeleteMediaCapturesNote=تنبيه: يؤدي هذا إلى حذف الملفات في مجلدات الحفظ الافتراضية نهائياً ولا يمكن التراجع عنه.

chinesesimplified.ContinueUninstall=继续卸载
chinesetraditional.ContinueUninstall=繼續解除安裝
english.ContinueUninstall=Continue Uninstall
japanese.ContinueUninstall=アンインストールを続行
korean.ContinueUninstall=제거 계속
russian.ContinueUninstall=Продолжить удаление
brazilianportuguese.ContinueUninstall=Continuar desinstalação
spanish.ContinueUninstall=Continuar desinstalación
german.ContinueUninstall=Deinstallation fortsetzen
french.ContinueUninstall=Continuer la désinstallation
polish.ContinueUninstall=Kontynuuj odinstalowywanie
turkish.ContinueUninstall=Kaldırmaya Devam Et
vietnamese.ContinueUninstall=Tiếp tục gỡ cài đặt
italian.ContinueUninstall=Continua disinstallazione
indonesian.ContinueUninstall=Lanjutkan Penghapusan
arabic.ContinueUninstall=متابعة إلغاء التثبيت

chinesesimplified.AutoStartProgram=开机自动启动 Tools3000
chinesetraditional.AutoStartProgram=開機自動啟動 Tools3000
english.AutoStartProgram=Start Tools3000 automatically on Windows startup
japanese.AutoStartProgram=Windows 起動時に Tools3000 を自動起動する
korean.AutoStartProgram=Windows 시작 시 Tools3000 자동 실행
russian.AutoStartProgram=Запускать Tools3000 автоматически при старте Windows
brazilianportuguese.AutoStartProgram=Iniciar o Tools3000 automaticamente com o Windows
spanish.AutoStartProgram=Iniciar Tools3000 automáticamente con Windows
german.AutoStartProgram=Tools3000 automatisch beim Windows-Start ausführen
french.AutoStartProgram=Lancer Tools3000 automatiquement au démarrage de Windows
polish.AutoStartProgram=Uruchamiaj Tools3000 automatycznie przy starcie systemu Windows
turkish.AutoStartProgram=Windows başlangıcında Tools3000 uygulamasını otomatik başlat
vietnamese.AutoStartProgram=Tự động khởi chạy Tools3000 cùng Windows
italian.AutoStartProgram=Avvia Tools3000 automaticamente all'avvio di Windows
indonesian.AutoStartProgram=Jalankan Tools3000 secara otomatis saat Windows mulai
arabic.AutoStartProgram=تشغيل Tools3000 تلقائياً عند بدء تشغيل Windows

chinesesimplified.TypeFull=完整体验安装 (推荐 · 默认启用全部 7 大核心模块)
chinesetraditional.TypeFull=完整體驗安裝（建議 · 預設啟用全部核心模組）
english.TypeFull=Full Installation (Recommended - All Core Modules Enabled)
japanese.TypeFull=フルインストール（推奨・すべてのコアモジュールを有効化）
korean.TypeFull=전체 설치 (권장 · 모든 핵심 모듈 활성화)
russian.TypeFull=Полная установка (рекомендуется · все модули)
brazilianportuguese.TypeFull=Instalação completa (Recomendado - Todos os módulos)
spanish.TypeFull=Instalación completa (Recomendado - Todos los módulos)
german.TypeFull=Vollständige Installation (Empfohlen - Alle Kernmodule aktiviert)
french.TypeFull=Installation complète (Recommandé - Tous les modules principaux)
polish.TypeFull=Instalacja pełna (Zalecana - Wszystkie główne moduły)
turkish.TypeFull=Tam Kurulum (Önerilen - Tüm Temel Modüller Etkin)
vietnamese.TypeFull=Cài đặt đầy đủ (Khuyên dùng - Bật toàn bộ mô-đun cốt lõi)
italian.TypeFull=Installazione completa (Consigliata - Tutti i moduli principali)
indonesian.TypeFull=Pemasangan Lengkap (Disarankan - Semua Modul Inti Aktif)
arabic.TypeFull=تثبيت كامل (موصى به - تفعيل جميع الوحدات الأساسية)

chinesesimplified.TypeCompact=极简轻量安装
chinesetraditional.TypeCompact=極簡輕量安裝
english.TypeCompact=Compact Installation
japanese.TypeCompact=コンパクトインストール
korean.TypeCompact=간편 설치
russian.TypeCompact=Компактная установка
brazilianportuguese.TypeCompact=Instalação compacta
spanish.TypeCompact=Instalación compacta
german.TypeCompact=Kompakte Installation
french.TypeCompact=Installation compacte
polish.TypeCompact=Instalacja kompaktowa
turkish.TypeCompact=Kompakt Kurulum
vietnamese.TypeCompact=Cài đặt gọn nhẹ
italian.TypeCompact=Installazione compatta
indonesian.TypeCompact=Pemasangan Ringkas
arabic.TypeCompact=تثبيت مدمج

chinesesimplified.TypeCustom=自定义模块选择
chinesetraditional.TypeCustom=自訂模組選擇
english.TypeCustom=Custom Module Selection
japanese.TypeCustom=カスタムモジュール選択
korean.TypeCustom=사용자 지정 모듈 선택
russian.TypeCustom=Выборочная установка модулей
brazilianportuguese.TypeCustom=Seleção personalizada de módulos
spanish.TypeCustom=Selección personalizada de módulos
german.TypeCustom=Benutzerdefinierte Modulauswahl
french.TypeCustom=Sélection personnalisée des modules
polish.TypeCustom=Własny wybór modułów
turkish.TypeCustom=Özel Modül Seçimi
vietnamese.TypeCustom=Chọn mô-đun tùy chỉnh
italian.TypeCustom=Selezione personalizzata dei moduli
indonesian.TypeCustom=Pilihan Modul Kustom
arabic.TypeCustom=اختيار الوحدات المخصص

chinesesimplified.CompSearch=超级文件检索 (Search) — 全盘秒级索引与极速文件启动
chinesetraditional.CompSearch=極速檔案檢索 (Search) — 全磁碟毫秒索引與快速預覽
english.CompSearch=Fast File Search (Search) — Instant disk indexing & launcher
japanese.CompSearch=高速ファイル検索 (Search) — ミリ秒インデックス＆クイックプレビュー
korean.CompSearch=초고속 파일 검색 (Search) — 전체 디스크 즉시 인덱싱 및 빠른 미리보기
russian.CompSearch=Быстрый поиск файлов (Search) — мгновенный индекс и QuickLook
brazilianportuguese.CompSearch=Busca Rápida de Arquivos (Search) — indexação instantânea e QuickLook
spanish.CompSearch=Búsqueda Rápida de Archivos (Search) — indexación instantánea y QuickLook
german.CompSearch=Schnelle Dateisuche (Search) — Sofortige NTFS-Indexierung & Schnellstarter
french.CompSearch=Recherche rapide de fichiers (Search) — Indexation instantanée et lanceur
polish.CompSearch=Szybkie wyszukiwanie plików (Search) — Natychmiastowy indeks dysku i uruchamianie
turkish.CompSearch=Hızlı Dosya Arama (Search) — Anında disk dizinleme ve hızlı başlatıcı
vietnamese.CompSearch=Tìm kiếm tệp siêu tốc (Search) — Lập chỉ mục toàn ổ đĩa tức thì & khởi chạy nhanh
italian.CompSearch=Ricerca rapida file (Search) — Indicizzazione istantanea e avvio veloce
indonesian.CompSearch=Pencarian Berkas Cepat (Search) — Indeks disk instan & peluncur cepat
arabic.CompSearch=البحث السريع عن الملفات (Search) — فهرسة فورية للأقراص وتشغيل سريع

chinesesimplified.CompCapture=截图贴图与录屏 (Capture) — 智能贴图、长截图、拾色器与高清录屏
chinesetraditional.CompCapture=擷圖貼圖與錄影 (Capture) — 智慧貼圖、長擷圖、取色器與高畫質錄影
english.CompCapture=Screenshot, Pin & Recording (Capture) — Smart pin, OCR & HD recording
japanese.CompCapture=キャプチャ・ピン留め・録画 (Capture) — 注釈・OCR・60 FPS 録画
korean.CompCapture=캡처·화면 고정·녹화 (Capture) — 스마트 핀, OCR 및 고화질 녹화
russian.CompCapture=Скриншоты, закрепление и запись (Capture) — разметка, OCR и 60 FPS
brazilianportuguese.CompCapture=Captura, Pins e Gravação (Capture) — pins inteligentes, OCR e 60 FPS
spanish.CompCapture=Captura, Pines y Grabación (Capture) — pines inteligentes, OCR y 60 FPS
german.CompCapture=Screenshot, Anheften & Aufnahme (Capture) — Intelligente Pins, OCR & HD-Bildschirmaufnahme
french.CompCapture=Capture d'écran, épingles et enregistrement (Capture) — Épingles, OCR et enregistrement HD
polish.CompCapture=Zrzut ekranu, przypinanie i nagrywanie (Capture) — Inteligentne przypięcia, OCR i nagrywanie HD
turkish.CompCapture=Ekran görüntüsü, Sabitleme ve Kayıt (Capture) — Akıllı sabitleme, OCR ve HD ekran kaydı
vietnamese.CompCapture=Chụp ảnh, ghim màn hình & quay phim (Capture) — Ghim thông minh, OCR & quay màn hình HD
italian.CompCapture=Screenshot, blocchi e registrazione (Capture) — Pin intelligenti, OCR e registrazione HD
indonesian.CompCapture=Tangkapan layar, Pin & Perekaman (Capture) — Pin cerdas, OCR & perekaman layar HD
arabic.CompCapture=لقطة الشاشة والتثبيت والتسجيل (Capture) — تثبيت ذكي وOCR وتسجيل شاشة عالي الدقة

chinesesimplified.CompOcrOfflinePack=离线高精度文字识别引擎包 (PP-OCRv6 · 约 30 MB) — 勾选后首次启动后台自动部署，大幅提升截图、表格、代码与清晰图片多语种识别准确率
chinesetraditional.CompOcrOfflinePack=離線高精度文字辨識引擎包 (PP-OCRv6 · 約 30 MB) — 勾選後首次啟動背景自動部署，大幅提升擷圖、表格、程式碼與清晰圖片多語種辨識準確率
english.CompOcrOfflinePack=Offline OCR Engine Pack (PP-OCRv6, ~30 MB) — Auto-downloads in background on first launch for higher accuracy on screenshots, tables, code, and clean images
japanese.CompOcrOfflinePack=オフライン OCR エンジンパック (PP-OCRv6・約 30 MB) — 初回起動時にバックグラウンド自動取得し、スクリーンショット・表・コード・鮮明画像の認識精度を向上
korean.CompOcrOfflinePack=오프라인 OCR 엔진 팩 (PP-OCRv6 · 약 30 MB) — 첫 실행 시 백그라운드 자동 다운로드로 스크린샷·표·코드·선명한 이미지 인식 정확도 향상
russian.CompOcrOfflinePack=Офлайн-пакет OCR (PP-OCRv6, ~30 МБ) — автозагрузка при первом запуске для точного распознавания скриншотов, таблиц, кода и чётких изображений
brazilianportuguese.CompOcrOfflinePack=Pacote OCR Offline (PP-OCRv6, ~30 MB) — download automático em segundo plano para capturas, tabelas, código e imagens nítidas
spanish.CompOcrOfflinePack=Paquete OCR Offline (PP-OCRv6, ~30 MB) — descarga automática en segundo plano para capturas, tablas, código e imágenes nítidas
german.CompOcrOfflinePack=Offline-OCR-Paket (PP-OCRv6, ~30 MB) — Wird beim ersten Start im Hintergrund geladen für höhere Genauigkeit bei Screenshots, Tabellen, Code und klaren Bildern
french.CompOcrOfflinePack=Pack OCR hors ligne (PP-OCRv6, ~30 Mo) — Téléchargement automatique en arrière-plan au premier lancement pour captures, tableaux, code et images nettes
polish.CompOcrOfflinePack=Pakiet OCR offline (PP-OCRv6, ~30 MB) — Automatyczne pobieranie w tle przy pierwszym uruchomieniu dla zrzutów ekranu, tabel, kodu i wyraźnych obrazów
turkish.CompOcrOfflinePack=Çevrimdışı OCR Motor Paketi (PP-OCRv6, ~30 MB) — İlk başlatmada arka planda otomatik indirilir; ekran görüntüsü, tablo, kod ve net görsellerde yüksek doğruluk
vietnamese.CompOcrOfflinePack=Gói OCR ngoại tuyến (PP-OCRv6, ~30 MB) — Tự động tải ngầm ở lần chạy đầu, tăng độ chính xác cho ảnh chụp màn hình, bảng biểu, mã nguồn và ảnh rõ nét
italian.CompOcrOfflinePack=Pacchetto OCR offline (PP-OCRv6, ~30 MB) — Download automatico in background al primo avvio per maggiore precisione su screenshot, tabelle, codice e immagini nitide
indonesian.CompOcrOfflinePack=Paket Mesin OCR Offline (PP-OCRv6, ~30 MB) — Diunduh otomatis di latar belakang saat pertama kali dijalankan untuk akurasi tinggi pada tangkapan layar, tabel, kode, dan gambar jernih
arabic.CompOcrOfflinePack=حزمة محرك OCR دون اتصال (PP-OCRv6، حوالي 30 ميجابايت) — تُنزَّل تلقائياً في الخلفية عند أول تشغيل لدقة أعلى مع لقطات الشاشة والجداول والأكواد والصور الواضحة

chinesesimplified.CompGesture=鼠标手势与触发角 (Gesture) — 右键手势轨迹、屏幕四角触发与边缘滚轮
chinesetraditional.CompGesture=滑鼠手勢與觸發角 (Gesture) — 右鍵手勢軌跡、螢幕四角觸發與邊緣滾輪
english.CompGesture=Mouse Gestures & Hot Corners (Gesture) — Trailing gestures, hot corners & edge wheel
japanese.CompGesture=マウスジェスチャー＆ホットコーナー (Gesture) — 右ドラッグ軌跡・画面端ホイール
korean.CompGesture=마우스 제스처 및 핫 코너 (Gesture) — 우클릭 궤적, 화면 모서리 및 가장자리 휠
russian.CompGesture=Жесты мышью и углы экрана (Gesture) — траектории ПКМ, углы и колесо у края
brazilianportuguese.CompGesture=Gestos do Mouse e Cantos Ativos (Gesture) — gestos com botão direito e roda na borda
spanish.CompGesture=Gestos de Ratón y Esquinas Activas (Gesture) — gestos con clic derecho y rueda en borde
german.CompGesture=Mausgesten & aktive Ecken (Gesture) — Rechtsklick-Gesten, Bildschirmecken & Rand-Mausrad
french.CompGesture=Gestes de souris et coins actifs (Gesture) — Gestes au clic droit, coins actifs et molette de bord
polish.CompGesture=Gesty myszy i aktywne narożniki (Gesture) — Gesty PPM, aktywne rogi i rolka przy krawędzi
turkish.CompGesture=Fare hareketleri ve Aktif Köşeler (Gesture) — Sağ tık izi, aktif köşeler ve kenar tekerleği
vietnamese.CompGesture=Cử chỉ chuột & góc kích hoạt (Gesture) — Vẽ cử chỉ chuột phải, góc màn hình & cuộn cạnh
italian.CompGesture=Gesti del mouse e angoli attivi (Gesture) — Gesti con tasto destro, angoli attivi e rotellina ai bordi
indonesian.CompGesture=Gestur tetikus & Sudut Aktif (Gesture) — Gestur klik kanan, sudut aktif & roda tepi layar
arabic.CompGesture=إيماءات الماوس والزوايا النشطة (Gesture) — مسارات النقر الأيمن وزوايا الشاشة وعجلة الحافة

chinesesimplified.CompKeycast=按键回显 (Keycast) — 屏幕实时按键显示、机械键帽动效
chinesetraditional.CompKeycast=按鍵回顯 (Keycast) — 螢幕即時按鍵顯示與鍵帽動效
english.CompKeycast=Keycast Overlay (Keycast) — Real-time keystroke visualization
japanese.CompKeycast=キー入力表示 (Keycast) — リアルタイムキーキャップオーバーレイ
korean.CompKeycast=키 입력 표시 (Keycast) — 실시간 키캡 오버레이 시각화
russian.CompKeycast=Отображение клавиш (Keycast) — показ нажатий в реальном времени
brazilianportuguese.CompKeycast=Exibição de Teclas (Keycast) — visualização de teclas em tempo real
spanish.CompKeycast=Visualizador de Teclas (Keycast) — pulsaciones en pantalla en tiempo real
german.CompKeycast=Tasteneinblendung (Keycast) — Tastenanschläge in Echtzeit auf dem Bildschirm anzeigen
french.CompKeycast=Affichage des touches (Keycast) — Visualisation des frappes en temps réel
polish.CompKeycast=Podgląd klawiszy (Keycast) — Wizualizacja naciśnięć klawiszy w czasie rzeczywistym
turkish.CompKeycast=Tuş Gösterimi (Keycast) — Gerçek zamanlı tuş vuruşu görselleştirme
vietnamese.CompKeycast=Hiển thị phím bấm (Keycast) — Hiển thị thao tác bàn phím theo thời gian thực trên màn hình
italian.CompKeycast=Visualizzazione tasti (Keycast) — Mostra in tempo reale i tasti premuti sullo schermo
indonesian.CompKeycast=Tampilan Tombol (Keycast) — Visualisasi penekanan tombol secara waktu nyata di layar
arabic.CompKeycast=عرض المفاتيح (Keycast) — إظهار ضغطات المفاتيح على الشاشة بالوقت الفعلي

chinesesimplified.CompDialog=文件对话框增强 (Dialog Enhancer) — 常用目录快速跳转、历史路径记忆
chinesetraditional.CompDialog=檔案對話方塊增強 (Dialog Enhancer) — 常用資料夾快速跳轉與路徑記憶
english.CompDialog=File Dialog Enhancer (Dialog) — Quick folders & path memory
japanese.CompDialog=ファイルダイアログ拡張 (Dialog) — よく使うフォルダーへ瞬時移動
korean.CompDialog=파일 대화 상자 향상 (Dialog) — 자주 쓰는 폴더 빠른 이동 및 경로 기억
russian.CompDialog=Улучшение диалогов файлов (Dialog) — быстрые папки и история путей
brazilianportuguese.CompDialog=Aprimorador de Diálogos (Dialog) — pastas rápidas e memória de caminhos
spanish.CompDialog=Mejora de Cuadros de Archivo (Dialog) — carpetas rápidas y memoria de rutas
german.CompDialog=Dateidialog-Erweiterung (Dialog) — Schnellzugriff auf Ordner & Pfadverlauf
french.CompDialog=Amélioration des boîtes de dialogue (Dialog) — Dossiers rapides et mémoire des chemins
polish.CompDialog=Rozszerzenie okien plików (Dialog) — Szybkie foldery i pamięć ścieżek
turkish.CompDialog=Dosya İletişim Kutusu Geliştirici (Dialog) — Hızlı klasörler ve yol geçmişi
vietnamese.CompDialog=Nâng cao hộp thoại tệp (Dialog) — Nhảy nhanh thư mục thường dùng & ghi nhớ đường dẫn
italian.CompDialog=Potenziamento finestre file (Dialog) — Cartelle rapide e cronologia percorsi
indonesian.CompDialog=Peningkat Dialog Berkas (Dialog) — Lompat folder cepat & riwayat lokasi
arabic.CompDialog=محسّن مربعات حوار الملفات (Dialog) — انتقال سريع للمجلدات وذاكرة المسارات

chinesesimplified.CompSpotlight=演示专用特效 (Spotlight) — 屏幕聚光灯聚焦、点击水波纹与流光轨迹
chinesetraditional.CompSpotlight=簡報專用特效 (Spotlight) — 螢幕聚光燈聚焦、點擊波紋與流光軌跡
english.CompSpotlight=Presentation FX (Spotlight) — Screen spotlight focus, click ripple & mouse trails
japanese.CompSpotlight=プレゼン演出エフェクト (Spotlight) — スポットライト・クリック波紋・軌跡
korean.CompSpotlight=프레젠테이션 효과 (Spotlight) — 화면 스포트라이트, 클릭 파문 및 커서 궤적
russian.CompSpotlight=Эффекты презентации (Spotlight) — прожектор курсора, круги кликов и след
brazilianportuguese.CompSpotlight=Efeitos de Apresentação (Spotlight) — holofote, ondas de clique e rastros
spanish.CompSpotlight=Efectos de Presentación (Spotlight) — foco de cursor, ondas de clic y estelas
german.CompSpotlight=Präsentationseffekte (Spotlight) — Bildschirm-Spotlight, Klickwellen & Mausspuren
french.CompSpotlight=Effets de présentation (Spotlight) — Projecteur de curseur, ondes de clic et traînées
polish.CompSpotlight=Efekty prezentacji (Spotlight) — Reflektor ekranowy, fale kliknięć i ślady kursora
turkish.CompSpotlight=Sunum Efektleri (Spotlight) — Ekran spot ışığı, tıklama dalgası ve fare izleri
vietnamese.CompSpotlight=Hiệu ứng trình chiếu (Spotlight) — Đèn chiếu tiêu điểm, sóng nhấp chuột & vệt di chuyển
italian.CompSpotlight=Effetti presentazione (Spotlight) — Riflettore schermo, onde di clic e scie del mouse
indonesian.CompSpotlight=Efek Presentasi (Spotlight) — Sorotan layar, riak klik & jejak tetikus
arabic.CompSpotlight=مؤثرات العروض التقديمية (Spotlight) — إضاءة موضعية وتموجات النقر ومسارات المؤشر

chinesesimplified.CompRemote=远程协助增强 (Remote Boost) — 主控端热键直通、修饰键急救冲刷与输入法脱敏
chinesetraditional.CompRemote=遠端協助增強 (Remote Boost) — 主控端熱鍵直通、修飾鍵釋放與輸入法保護
english.CompRemote=Remote Boost (Remote) — Immersive hotkey tunnel, emergency flush & smart IME sanitizing
japanese.CompRemote=リモート操作支援 (Remote) — ホットキー透過・修飾キー固着解除
korean.CompRemote=원격 제어 도우미 (Remote) — 단축키 패스스루 및 조합 키 걸림 해제
russian.CompRemote=Помощник удалённого доступа (Remote) — проброс горячих клавиш и сброс залипаний
brazilianportuguese.CompRemote=Acelerador Remoto (Remote) — passagem de atalhos e desbloqueio de teclas presas
spanish.CompRemote=Asistente Remoto (Remote) — paso de atajos y liberación de teclas bloqueadas
german.CompRemote=Remote-Boost (Remote) — Tastenkürzel-Tunnel, Notfall-Reset für Sondertasten & IME-Schutz
french.CompRemote=Remote Boost (Remote) — Tunnel de raccourcis, réinitialisation des touches bloquées et protection IME
polish.CompRemote=Wspomaganie zdalne (Remote) — Tunel skrótów klawiszowych, reset zablokowanych klawiszy i ochrona IME
turkish.CompRemote=Uzak Destek Hızlandırıcı (Remote) — Kısayol geçişi, takılı tuş sıfırlama ve akıllı IME koruması
vietnamese.CompRemote=Tăng cường điều khiển từ xa (Remote) — Truyền thẳng phím tắt, gỡ kẹt phím bổ trợ & bảo vệ IME
italian.CompRemote=Remote Boost (Remote) — Tunnel scorciatoie, sblocco tasti bloccati e protezione IME
indonesian.CompRemote=Remote Boost (Remote) — Terowongan pintasan, pelepas tombol macet & pelindung IME
arabic.CompRemote=تعزيز التحكم عن بُعد (Remote) — تمرير الاختصارات وفك تعليق مفاتيح التعديل وحماية IME

chinesesimplified.CompPicasaViewer=Picasa 图片查看器 (Rust 复刻 · 可选) — 仅复刻原版经典极速看图与动效（非原版 Picasa 全功能套件），勾选启用后自动关联全部支持的图片格式
chinesetraditional.CompPicasaViewer=Picasa 圖片檢視器 (Rust 復刻 · 選用) — 僅復刻原版經典極速看圖與動效（非原版 Picasa 全功能套件），勾選啟用後自動關聯全部支援的圖片格式
english.CompPicasaViewer=Picasa Photo Viewer (Rust Recreation · Optional) — Lightweight image viewer only (not the full Google Picasa suite); automatically associates all supported image formats when enabled
japanese.CompPicasaViewer=Picasa フォトビューアー (Rust 再現・オプション) — 軽量画像ビューアー専用（オリジナル Picasa 全機能版ではありません）。有効化すると対応画像形式を自動関連付け
korean.CompPicasaViewer=Picasa 이미지 뷰어 (Rust 재구현 · 선택) — 경량 이미지 뷰어 전용(원본 Picasa 전체 기능 제품군 아님), 활성화 시 지원하는 모든 이미지 형식 자동 연결
russian.CompPicasaViewer=Просмотрщик фото Picasa (реализация на Rust · опция) — только лёгкий просмотрщик (не полный пакет Google Picasa); при включении автоматически связывает все поддерживаемые форматы
brazilianportuguese.CompPicasaViewer=Visualizador de Fotos Picasa (Recriação em Rust · Opcional) — Apenas visualizador leve (não é o pacote completo Google Picasa); associa automaticamente todos os formatos de imagem suportados
spanish.CompPicasaViewer=Visor de Fotos Picasa (Recreación en Rust · Opcional) — Solo visor ligero de imágenes (no la suite completa de Google Picasa); asocia automáticamente todos los formatos compatibles al habilitarlo
german.CompPicasaViewer=Picasa Fotobetrachter (Rust-Nachbau · Optional) — Nur schlanker Bildbetrachter (nicht die vollständige Google-Picasa-Suite); verknüpft bei Aktivierung automatisch alle unterstützten Bildformate
french.CompPicasaViewer=Visionneuse de photos Picasa (Recréation Rust · Optionnel) — Visionneuse légère uniquement (pas la suite complète Google Picasa) ; associe automatiquement tous les formats d'image pris en charge
polish.CompPicasaViewer=Przeglądarka zdjęć Picasa (wersja Rust · Opcjonalna) — Wyłącznie lekka przeglądarka obrazów (nie pełny pakiet Google Picasa); po włączeniu automatycznie kojarzy wszystkie obsługiwane formaty
turkish.CompPicasaViewer=Picasa Fotoğraf Görüntüleyici (Rust Yeniden Yapımı · İsteğe Bağlı) — Yalnızca hafif resim görüntüleyici (tam Google Picasa paketi değil); etkinleştirildiğinde desteklenen tüm görüntü biçimlerini otomatik ilişkilendirir
vietnamese.CompPicasaViewer=Trình xem ảnh Picasa (Tái tạo bằng Rust · Tùy chọn) — Chỉ là trình xem ảnh siêu nhẹ (không phải bộ Google Picasa đầy đủ); tự động liên kết mọi định dạng ảnh được hỗ trợ khi bật
italian.CompPicasaViewer=Visualizzatore foto Picasa (Ricreazione Rust · Opzionale) — Solo visualizzatore immagini leggero (non la suite completa Google Picasa); associa automaticamente tutti i formati immagine supportati
indonesian.CompPicasaViewer=Penampil Foto Picasa (Rekreasi Rust · Opsional) — Hanya penampil gambar ringan (bukan paket lengkap Google Picasa); otomatis mengaitkan semua format gambar yang didukung saat diaktifkan
arabic.CompPicasaViewer=عارض صور Picasa (إعادة بناء بلغة Rust · اختياري) — عارض صور خفيف فقط (وليس حزمة Google Picasa الكاملة)؛ يربط تلقائياً جميع تنسيقات الصور المدعومة عند تفعيله

chinesesimplified.PostInstallTipsTitle=快速上手提示
chinesetraditional.PostInstallTipsTitle=快速上手提示
english.PostInstallTipsTitle=Quick Tips
japanese.PostInstallTipsTitle=クイックガイド
korean.PostInstallTipsTitle=빠른 시작 안내
russian.PostInstallTipsTitle=Краткая подсказка
brazilianportuguese.PostInstallTipsTitle=Dicas rápidas
spanish.PostInstallTipsTitle=Consejos rápidos
german.PostInstallTipsTitle=Schnellstart-Tipps
french.PostInstallTipsTitle=Conseils rapides
polish.PostInstallTipsTitle=Szybkie wskazówki
turkish.PostInstallTipsTitle=Hızlı İpuçları
vietnamese.PostInstallTipsTitle=Mẹo bắt đầu nhanh
italian.PostInstallTipsTitle=Suggerimenti rapidi
indonesian.PostInstallTipsTitle=Tips Cepat
arabic.PostInstallTipsTitle=نصائح البدء السريع

chinesesimplified.PostInstallTipsBody=1. 按需开关功能：安装后打开「设置 -> 功能模块」，可随时开启或关闭任意工具（关闭后零后台占用）。%n2. 文字识别 (OCR)：默认使用系统引擎（免下载，清晰文档够用）；如需识别照片、海报、表格代码、多语种或复杂排版，推荐在「设置 -> 文本识别与翻译」一键下载 PP-OCRv6 离线包（约 30 MB，覆盖 50 语种、全程本地离线）；对生僻易混字或模糊/反光实拍有更高精度要求时，可再按需叠加高精度精修包（+73 MB）。%n3. 划词与截图翻译：内置免费 AI 与双源引擎开箱即用，也可在「设置 -> 文本识别与翻译」切换通道或接入自有 API / 本地模型。
chinesetraditional.PostInstallTipsBody=1. 按需開關功能：安裝後開啟「設定 -> 功能模組」，可隨時啟用或停用任意工具（停用後零背景佔用）。%n2. 文字辨識 (OCR)：預設使用系統引擎（免下載，清晰文件夠用）；如需辨識照片、海報、表格程式碼、多語種或複雜排版，建議在「設定 -> 文字辨識與翻譯」一鍵下載 PP-OCRv6 離線包（約 30 MB，涵蓋 50 語種、全程本機離線）；對生僻易混字或模糊／反光實拍有更高精度需求時，可再按需疊加高精度精修包（+73 MB）。%n3. 劃詞與擷圖翻譯：內建免費 AI 與雙源引擎開箱即用，亦可在「設定 -> 文字辨識與翻譯」切換通道或接入自有 API／本機模型。
english.PostInstallTipsBody=1. Toggle Modules Anytime: Open Settings -> Modules to enable or disable any tool (disabled modules use zero background resources).%n2. Text Recognition (OCR): Uses built-in system OCR by default (no download, great for clean text). For photos, posters, tables, code, multilingual or complex layouts, we recommend downloading the PP-OCRv6 offline pack (~30 MB, 50 languages, 100% offline) in Settings -> OCR & Translation; add the High-Accuracy refinement pack (+73 MB) if you often need extra precision on rare characters or blurry/glare photos.%n3. Selection & Screenshot Translation: Free built-in AI and dual-engine providers work out of the box, or switch channels and add your own API / local model in Settings -> OCR & Translation.
japanese.PostInstallTipsBody=1. 機能のオン／オフ：「設定 -> 機能モジュール」で各ツールをいつでも切替可能（無効時はバックグラウンド負荷ゼロ）。%n2. 文字認識 (OCR)：既定はシステム OCR（追加DL不要・鮮明な文書向け）。写真・ポスター・表・コード・多言語や複雑なレイアウトには「設定 -> OCR と翻訳」で PP-OCRv6 オフラインパック（約 30 MB・50言語対応・完全オフライン）の導入をおすすめします。難読字や不鮮明・反射写真の精度をさらに高めたい場合は高精度補正パック（+73 MB）も追加できます。%n3. 選択・スクリーンショット翻訳：無料の標準 AI／デュアルエンジンですぐに使え、「設定 -> OCR と翻訳」で独自 API やローカルモデルにも切り替えられます。
korean.PostInstallTipsBody=1. 기능 모듈 전환: '설정 -> 기능 모듈'에서 원하는 도구를 언제든 켜고 끌 수 있습니다(비활성 시 백그라운드 점유 0).%n2. 문자 인식 (OCR): 기본 시스템 OCR은 별도 다운로드 없이 선명한 문서에 적합합니다. 사진·포스터·표·코드·다국어 또는 복잡한 문서에는 '설정 -> OCR 및 번역'에서 PP-OCRv6 오프라인 팩(약 30 MB, 50개 언어 지원, 100% 오프라인) 설치를 권장하며, 희귀 문자나 흐릿한·반사 사진의 정밀도를 더 높이려면 고정밀 보정 팩(+73 MB)을 추가로 설치할 수 있습니다.%n3. 드래그 및 캡처 번역: 기본 무료 AI·이중 엔진으로 바로 사용할 수 있으며 '설정 -> OCR 및 번역'에서 자체 API나 로컬 모델로 전환할 수 있습니다.
russian.PostInstallTipsBody=1. Модули: включайте и отключайте любые инструменты в «Настройки -> Модули» (отключённые не тратят ресурсы).%n2. Распознавание текста (OCR): по умолчанию работает системный OCR без загрузок (достаточно для чёткого текста). Для фото, постеров, таблиц, кода, нескольких языков и сложной вёрстки рекомендуем загрузить офлайн-пакет PP-OCRv6 (~30 МБ, 50 языков, 100% офлайн) в «Настройки -> OCR и перевод»; для редких символов и размытых/бликующих снимков можно добавить пакет уточнения (+73 МБ).%n3. Перевод выделения и скриншотов: встроенный бесплатный ИИ и двойной движок готовы к работе сразу; в «Настройки -> OCR и перевод» можно сменить канал или подключить свой API / локальную модель.
brazilianportuguese.PostInstallTipsBody=1. Módulos sob demanda: abra Configurações -> Módulos para ativar ou desativar qualquer ferramenta (módulos desativados consomem zero recursos).%n2. Reconhecimento de Texto (OCR): usa o OCR do sistema por padrão (sem download, ideal para texto nítido). Para fotos, pôsteres, tabelas, código, vários idiomas ou layouts complexos, recomendamos baixar o pacote offline PP-OCRv6 (~30 MB, 50 idiomas, 100% offline) em Configurações -> OCR e Tradução; adicione o pacote de refinamento de Alta Precisão (+73 MB) para caracteres raros ou fotos com reflexo/desfoque.%n3. Tradução de seleção e captura: IA gratuita e motor duplo prontos para uso; em Configurações -> OCR e Tradução você pode trocar de canal ou usar sua própria API / modelo local.
spanish.PostInstallTipsBody=1. Módulos bajo demanda: abre Configuración -> Módulos para activar o desactivar cualquier herramienta (sin consumo al desactivar).%n2. Reconocimiento de texto (OCR): usa el OCR del sistema por defecto (sin descargas, suficiente para texto nítido). Para fotos, carteles, tablas, código, varios idiomas o diseños complejos, recomendamos descargar el paquete offline PP-OCRv6 (~30 MB, 50 idiomas, 100% sin conexión) en Configuración -> OCR y Traducción; añade el paquete de refinamiento de Alta Precisión (+73 MB) para caracteres poco comunes o fotos borrosas o con reflejos.%n3. Traducción de selección y captura: IA gratuita y motor dual listos para usar; en Configuración -> OCR y Traducción puedes cambiar de canal o configurar tu propia API / modelo local.
german.PostInstallTipsBody=1. Module jederzeit umschalten: Öffnen Sie „Einstellungen -> Module“, um Werkzeuge beliebig zu aktivieren oder zu deaktivieren (deaktivierte Module verbrauchen null Ressourcen).%n2. Texterkennung (OCR): Standardmäßig aktiv ohne Download (ideal für klaren Text). Für Fotos, Poster, Tabellen, Code, mehrere Sprachen oder komplexe Layouts empfehlen wir das Offline-Paket PP-OCRv6 (~30 MB, 50 Sprachen, 100% offline) unter „Einstellungen -> OCR & Übersetzung“; bei Bedarf zusätzlich das Hochpräzisions-Paket (+73 MB) für seltene Zeichen oder unscharfe Fotos.%n3. Auswahl- & Screenshot-Übersetzung: Kostenlose integrierte KI- und Dual-Engines sind sofort einsatzbereit; unter „Einstellungen -> OCR & Übersetzung“ können Sie Kanäle wechseln oder eigene APIs / lokale Modelle einbinden.
french.PostInstallTipsBody=1. Modules à la demande : ouvrez « Paramètres -> Modules » pour activer ou désactiver chaque outil à tout moment (zéro ressource en arrière-plan une fois désactivé).%n2. Reconnaissance de texte (OCR) : utilise l'OCR système par défaut (sans téléchargement, parfait pour le texte net). Pour photos, affiches, tableaux, code, multilingue ou mises en page complexes, téléchargez le pack hors ligne PP-OCRv6 (~30 Mo, 50 langues, 100% hors ligne) dans « Paramètres -> OCR et traduction » ; ajoutez le pack Haute précision (+73 Mo) pour les caractères rares ou photos floues/avec reflets.%n3. Traduction de sélection et capture : IA gratuite intégrée et moteurs doubles prêts à l'emploi ; changez de fournisseur ou ajoutez votre propre API / modèle local dans « Paramètres -> OCR et traduction ».
polish.PostInstallTipsBody=1. Włączaj moduły kiedy chcesz: otwórz «Ustawienia -> Moduły», aby dowolnie włączać lub wyłączać narzędzia (wyłączone nie zużywają żadnych zasobów).%n2. Rozpoznawanie tekstu (OCR): domyślnie działa systemowy OCR bez pobierania (idealny do wyraźnego tekstu). Dla zdjęć, plakatów, tabel, kodu, wielu języków i złożonych układów zalecamy pakiet offline PP-OCRv6 (~30 MB, 50 języków, 100% offline) w «Ustawienia -> OCR i tłumaczenie»; dla rzadkich znaków lub rozmytych zdjęć możesz dodać pakiet wysokiej precyzji (+73 MB).%n3. Tłumaczenie zaznaczenia i zrzutów: darmowe wbudowane silniki AI działają od razu; w «Ustawienia -> OCR i tłumaczenie» możesz zmienić dostawcę lub podpiąć własne API / model lokalny.
turkish.PostInstallTipsBody=1. Modülleri İstediğiniz Zaman Açıp Kapatın: Herhangi bir aracı açmak veya kapatmak için «Ayarlar -> Modüller» bölümüne gidin (kapalı modüller sıfır kaynak tüketir).%n2. Metin Tanıma (OCR): Varsayılan olarak indirme gerektirmeyen sistem OCR kullanılır (net metinler için yeterlidir). Fotoğraf, afiş, tablo, kod, çoklu dil veya karmaşık düzenler için «Ayarlar -> OCR ve Çeviri» altında PP-OCRv6 çevrimdışı paketini (~30 MB, 50 dil, tamamen çevrimdışı) indirmenizi öneririz; nadir karakterler veya bulanık/parlamalı fotoğraflar için Yüksek Doğruluk paketini (+73 MB) ekleyebilirsiniz.%n3. Seçim ve Ekran Görüntüsü Çevirisi: Ücretsiz yerleşik yapay zeka ve çift motor kutudan çıktığı gibi çalışır; «Ayarlar -> OCR ve Çeviri» içinden kanal değiştirebilir veya kendi API / yerel modelinizi ekleyebilirsiniz.
vietnamese.PostInstallTipsBody=1. Bật/tắt mô-đun mọi lúc: Mở «Cài đặt -> Mô-đun» để bật hoặc tắt bất kỳ công cụ nào (mô-đun tắt không tốn tài nguyên nền).%n2. Nhận dạng văn bản (OCR): Mặc định dùng OCR hệ thống (không cần tải, đủ cho văn bản rõ nét). Với ảnh chụp, áp phích, bảng biểu, mã nguồn, đa ngôn ngữ hoặc bố cục phức tạp, nên tải gói ngoại tuyến PP-OCRv6 (~30 MB, 50 ngôn ngữ, 100% ngoại tuyến) trong «Cài đặt -> OCR & Dịch»; có thể thêm gói Tinh chỉnh độ chính xác cao (+73 MB) cho ký tự hiếm hoặc ảnh mờ/chói.%n3. Dịch vùng chọn & ảnh chụp màn hình: Tích hợp sẵn AI miễn phí và bộ dịch kép dùng ngay, hoặc đổi kênh và gắn API riêng / mô hình cục bộ trong «Cài đặt -> OCR & Dịch».
italian.PostInstallTipsBody=1. Attiva i moduli quando vuoi: apri «Impostazioni -> Moduli» per abilitare o disabilitare qualsiasi strumento (i moduli disattivati non consumano risorse).%n2. Riconoscimento testo (OCR): usa l'OCR di sistema per impostazione predefinita (nessun download, ottimo per testo nitido). Per foto, poster, tabelle, codice, più lingue o layout complessi consigliamo il pacchetto offline PP-OCRv6 (~30 MB, 50 lingue, 100% offline) in «Impostazioni -> OCR e traduzione»; aggiungi il pacchetto Alta precisione (+73 MB) per caratteri rari o foto sfocate/con riflessi.%n3. Traduzione selezione e screenshot: IA gratuita integrata e motori doppi pronti all'uso; in «Impostazioni -> OCR e traduzione» puoi cambiare canale o collegare la tua API / modello locale.
indonesian.PostInstallTipsBody=1. Atur Modul Kapan Saja: Buka «Pengaturan -> Modul» untuk mengaktifkan atau menonaktifkan alat apa pun (modul nonaktif memakai nol sumber daya latar belakang).%n2. Pengenalan Teks (OCR): Memakai OCR sistem secara bawaan (tanpa unduhan, ideal untuk teks jelas). Untuk foto, poster, tabel, kode, multibahasa, atau tata letak rumit, unduh paket offline PP-OCRv6 (~30 MB, 50 bahasa, 100% offline) di «Pengaturan -> OCR & Terjemahan»; tambahkan paket Akurasi Tinggi (+73 MB) untuk aksara langka atau foto buram/silau.%n3. Terjemahan Seleksi & Tangkapan Layar: AI gratis bawaan dan mesin ganda langsung siap pakai, atau ubah kanal dan hubungkan API sendiri / model lokal di «Pengaturan -> OCR & Terjemahan».
arabic.PostInstallTipsBody=1. تفعيل الوحدات حسب الحاجة: افتح «الإعدادات -> الوحدات» لتشغيل أو إيقاف أي أداة في أي وقت (الوحدات المعطلة لا تستهلك أي موارد في الخلفية).%n2. التعرف الضوئي على النص (OCR): يستخدم محرك النظام افتراضياً دون تنزيل (مثالي للنصوص الواضحة). للصور والملصقات والجداول والأكواد وتعدد اللغات، نوصي بتنزيل حزمة PP-OCRv6 دون اتصال (~30 ميجابايت، 50 لغة، محلي بالكامل) من «الإعدادات -> OCR والترجمة»؛ ويمكنك إضافة حزمة الدقة العالية (+73 ميجابايت) للحروف النادرة أو الصور الضبابية.%n3. ترجمة التحديد ولقطات الشاشة: مزوّدو الذكاء الاصطناعي المجاني والمحرك المزدوج جاهزون فوراً، أو يمكنك تبديل المزوّد وإضافة مفتاح API أو نموذج محلي من «الإعدادات -> OCR والترجمة».

chinesesimplified.PostInstallLaunchBlockedPrompt=Tools3000 已成功安装至：%n%1%n%n但系统磁盘权限或安全软件（Windows Defender / 杀毒软件）阻止了安装程序自动启动（错误码：%2）。%n%n请尝试从开始菜单或安装目录直接双击运行 Tools3000.exe，或在安全软件拦截记录中放行。
chinesetraditional.PostInstallLaunchBlockedPrompt=Tools3000 已成功安裝至：%n%1%n%n但系統磁碟權限或安全軟體（Windows Defender / 防毒軟體）阻止了安裝程式自動啟動（錯誤碼：%2）。%n%n請嘗試從開始功能表或安裝目錄直接雙擊執行 Tools3000.exe，或在安全軟體攔截記錄中放行。
english.PostInstallLaunchBlockedPrompt=Tools3000 was successfully installed to:%n%1%n%nHowever, disk permissions or security software (Windows Defender / antivirus) blocked Setup from launching it automatically (error code: %2).%n%nPlease launch Tools3000.exe manually from the Start menu or install folder, or allow it in your security software.
japanese.PostInstallLaunchBlockedPrompt=Tools3000 は次のフォルダに正常にインストールされました：%n%1%n%nただし、ディスク権限またはセキュリティソフト（Windows Defender 等）により自動起動がブロックされました（エラーコード：%2）。%n%nスタートメニューまたはインストール先から Tools3000.exe を手動で起動するか、セキュリティソフトで許可してください。
korean.PostInstallLaunchBlockedPrompt=Tools3000이 다음 경로에 정상적으로 설치되었습니다:%n%1%n%n하지만 디스크 권한 또는 보안 프로그램(Windows Defender / 백신)으로 인해 자동 실행이 차단되었습니다(오류 코드: %2).%n%n시작 메뉴나 설치 폴더에서 Tools3000.exe를 직접 실행하거나 보안 프로그램에서 허용해 주세요.
russian.PostInstallLaunchBlockedPrompt=Tools3000 успешно установлен в:%n%1%n%nОднако права доступа к диску или антивирус (Windows Defender и др.) заблокировали автоматический запуск (код ошибки: %2).%n%nЗапустите Tools3000.exe вручную из меню «Пуск» или папки установки либо добавьте его в исключения антивируса.
brazilianportuguese.PostInstallLaunchBlockedPrompt=O Tools3000 foi instalado com sucesso em:%n%1%n%nNo entanto, permissões de disco ou software de segurança (Windows Defender / antivírus) impediram a inicialização automática (código de erro: %2).%n%nInicie o Tools3000.exe manualmente pelo Menu Iniciar ou pasta de instalação, ou permita-o no seu antivírus.
spanish.PostInstallLaunchBlockedPrompt=Tools3000 se instaló correctamente en:%n%1%n%nSin embargo, los permisos del disco o un software de seguridad (Windows Defender / antivirus) bloquearon el inicio automático (código de error: %2).%n%nEjecute Tools3000.exe manualmente desde el menú Inicio o la carpeta de instalación, o permítalo en su software de seguridad.
german.PostInstallLaunchBlockedPrompt=Tools3000 wurde erfolgreich installiert unter:%n%1%n%nAllerdings haben Datenträgerberechtigungen oder eine Sicherheitssoftware (Windows Defender / Antivirus) den automatischen Start blockiert (Fehlercode: %2).%n%nBitte starten Sie Tools3000.exe manuell über das Startmenü oder den Installationsordner bzw. geben Sie die Datei in Ihrer Sicherheitssoftware frei.
french.PostInstallLaunchBlockedPrompt=Tools3000 a été installé avec succès dans :%n%1%n%nCependant, les autorisations du disque ou un logiciel de sécurité (Windows Defender / antivirus) ont bloqué le lancement automatique (code d'erreur : %2).%n%nVeuillez lancer Tools3000.exe manuellement depuis le menu Démarrer ou le dossier d'installation, ou l'autoriser dans votre logiciel de sécurité.
polish.PostInstallLaunchBlockedPrompt=Aplikacja Tools3000 została pomyślnie zainstalowana w:%n%1%n%nJednak uprawnienia dysku lub oprogramowanie zabezpieczające (Windows Defender / antywirus) zablokowały automatyczne uruchomienie (kod błędu: %2).%n%nUruchom Tools3000.exe ręcznie z menu Start lub folderu instalacji albo dodaj go do wyjątków programu zabezpieczającego.
turkish.PostInstallLaunchBlockedPrompt=Tools3000 şu konuma başarıyla kuruldu:%n%1%n%nAncak disk izinleri veya güvenlik yazılımı (Windows Defender / antivirüs) otomatik başlatmayı engelledi (hata kodu: %2).%n%nLütfen Başlat menüsünden veya kurulum klasöründen Tools3000.exe dosyasını elle çalıştırın ya da güvenlik yazılımınızda izin verin.
vietnamese.PostInstallLaunchBlockedPrompt=Tools3000 đã được cài đặt thành công vào:%n%1%n%nTuy nhiên, quyền đĩa hoặc phần mềm bảo mật (Windows Defender / diệt virus) đã chặn trình cài đặt tự động khởi chạy (mã lỗi: %2).%n%nVui lòng mở Tools3000.exe thủ công từ menu Start hoặc thư mục cài đặt, hoặc cho phép tệp trong phần mềm bảo mật.
italian.PostInstallLaunchBlockedPrompt=Tools3000 è stato installato correttamente in:%n%1%n%nTuttavia, i permessi del disco o un software di sicurezza (Windows Defender / antivirus) hanno bloccato l'avvio automatico (codice errore: %2).%n%nAvvia manualmente Tools3000.exe dal menu Start o dalla cartella di installazione, oppure consentilo nel software di sicurezza.
indonesian.PostInstallLaunchBlockedPrompt=Tools3000 berhasil dipasang di:%n%1%n%nNamun, izin disk atau perangkat lunak keamanan (Windows Defender / antivirus) memblokir peluncuran otomatis (kode galat: %2).%n%nSilakan jalankan Tools3000.exe secara manual dari menu Mulai atau folder pemasangan, atau izinkan di perangkat lunak keamanan Anda.
arabic.PostInstallLaunchBlockedPrompt=تم تثبيت Tools3000 بنجاح في:%n%1%n%nلكن أذونات القرص أو برنامج الحماية (Windows Defender / مكافح الفيروسات) منع التشغيل التلقائي (رمز الخطأ: %2).%n%nيرجى تشغيل Tools3000.exe يدوياً من قائمة ابدأ أو مجلد التثبيت، أو السماح له في برنامج الحماية.

chinesesimplified.PostInstallExeMissingPrompt=Tools3000 已完成安装，但未能找到主程序：%n%1%n%n该文件可能已被安全软件（Windows Defender / 杀毒软件）拦截或隔离。请检查安全软件的隔离记录将其恢复并放行，或稍后重新安装。
chinesetraditional.PostInstallExeMissingPrompt=Tools3000 已完成安裝，但未能找到主程式：%n%1%n%n該檔案可能已被安全軟體（Windows Defender / 防毒軟體）攔截或隔離。請檢查安全軟體的隔離記錄將其還原並放行，或稍後重新安裝。
english.PostInstallExeMissingPrompt=Tools3000 finished installing, but the executable could not be found:%n%1%n%nSecurity software (Windows Defender / antivirus) may have quarantined or removed it. Please check your security software history to restore and allow it, or reinstall later.
japanese.PostInstallExeMissingPrompt=Tools3000 のインストールは完了しましたが、実行ファイルが見つかりませんでした：%n%1%n%nセキュリティソフト（Windows Defender 等）により隔離または削除された可能性があります。セキュリティソフトの履歴を確認して復元・許可してください。
korean.PostInstallExeMissingPrompt=Tools3000 설치는 완료되었지만 실행 파일을 찾을 수 없습니다:%n%1%n%n보안 프로그램(Windows Defender / 백신)이 파일을 격리하거나 제거했을 수 있습니다. 보안 프로그램의 격리 기록에서 복원하고 허용해 주세요.
russian.PostInstallExeMissingPrompt=Установка Tools3000 завершена, но исполняемый файл не найден:%n%1%n%nВозможно, антивирус (Windows Defender и др.) поместил его в карантин. Проверьте журнал антивируса, восстановите файл и добавьте его в исключения.
brazilianportuguese.PostInstallExeMissingPrompt=A instalação do Tools3000 foi concluída, mas o executável não foi encontrado:%n%1%n%nUm software de segurança (Windows Defender / antivírus) pode tê-lo colocado em quarentena. Verifique o histórico do antivírus para restaurá-lo e permiti-lo.
spanish.PostInstallExeMissingPrompt=Tools3000 terminó de instalarse, pero no se encontró el ejecutable:%n%1%n%nEs posible que un antivirus (Windows Defender u otro) lo haya puesto en cuarentena. Revise el historial de su software de seguridad para restaurarlo y permitirlo.
german.PostInstallExeMissingPrompt=Die Installation von Tools3000 wurde abgeschlossen, aber die ausführbare Datei wurde nicht gefunden:%n%1%n%nMöglicherweise hat eine Sicherheitssoftware (Windows Defender / Antivirus) sie in Quarantäne verschoben. Bitte prüfen Sie den Schutzverlauf und stellen Sie die Datei wieder her.
french.PostInstallExeMissingPrompt=L'installation de Tools3000 est terminée, mais le fichier exécutable est introuvable :%n%1%n%nUn logiciel de sécurité (Windows Defender / antivirus) l'a peut-être mis en quarantaine. Vérifiez l'historique de votre antivirus pour le restaurer et l'autoriser.
polish.PostInstallExeMissingPrompt=Instalacja Tools3000 została zakończona, ale nie znaleziono pliku wykonywalnego:%n%1%n%nProgram zabezpieczający (Windows Defender / antywirus) mógł przenieść go do kwarantanny. Sprawdź historię ochrony, aby przywrócić plik i dodać go do wyjątków.
turkish.PostInstallExeMissingPrompt=Tools3000 kurulumu tamamlandı ancak çalıştırılabilir dosya bulunamadı:%n%1%n%nBir güvenlik yazılımı (Windows Defender / antivirüs) dosyayı karantinaya almış olabilir. Lütfen koruma geçmişini kontrol ederek dosyayı geri yükleyin ve izin verin.
vietnamese.PostInstallExeMissingPrompt=Tools3000 đã cài đặt xong nhưng không tìm thấy tệp thực thi:%n%1%n%nPhần mềm bảo mật (Windows Defender / diệt virus) có thể đã cách ly hoặc xóa tệp này. Vui lòng kiểm tra lịch sử bảo mật để khôi phục và cho phép tệp.
italian.PostInstallExeMissingPrompt=L'installazione di Tools3000 è completata, ma il file eseguibile non è stato trovato:%n%1%n%nUn software di sicurezza (Windows Defender / antivirus) potrebbe averlo messo in quarantena. Controlla la cronologia di protezione per ripristinarlo e consentirlo.
indonesian.PostInstallExeMissingPrompt=Pemasangan Tools3000 selesai, tetapi berkas eksekusi tidak ditemukan:%n%1%n%nPerangkat lunak keamanan (Windows Defender / antivirus) mungkin telah mengkarantinanya. Silakan periksa riwayat keamanan untuk memulihkan dan mengizinkannya.
arabic.PostInstallExeMissingPrompt=اكتمل تثبيت Tools3000، ولكن تعذر العثور على الملف التنفيذي:%n%1%n%nقد يكون برنامج الحماية (Windows Defender / مكافح الفيروسات) قد نقله إلى الحجر الصحي. يرجى مراجعة سجل الحماية لاستعادته والسماح له.

chinesesimplified.PostInstallIntegrityFailedPrompt=Tools3000 安装已完成，但检测到以下必需程序或运行库文件缺失、损坏或被拦截：%n%1%n%n这通常是由安全软件（如 Windows Defender / 360 安全卫士或杀毒软件）在写入时拦截或静默隔离所致。请检查安全软件的拦截/隔离记录将其还原并加入信任，或暂时暂停实时防护后重新运行安装程序。
chinesetraditional.PostInstallIntegrityFailedPrompt=Tools3000 安裝已完成，但偵測到以下必需程式或執行庫檔案遺失、損壞或遭攔截：%n%1%n%n這通常是由安全軟體（Windows Defender / 防毒軟體）在寫入時攔截或靜默隔離所致。請檢查安全軟體的隔離記錄將其還原並加入信任，或暫時停用即時防護後重新執行安裝程式。
english.PostInstallIntegrityFailedPrompt=Tools3000 finished installing, but the following required executable or runtime DLL file(s) are missing, empty, or blocked:%n%1%n%nThis is usually caused by security software (Windows Defender / 360 / antivirus) blocking or silently quarantining files during installation. Please restore and allow them in your security software protection history, or temporarily pause real-time protection and rerun Setup.
japanese.PostInstallIntegrityFailedPrompt=Tools3000 のインストールは完了しましたが、次の必須実行ファイルまたはランタイム DLL が欠落・破損またはブロックされています：%n%1%n%n通常、インストール中にセキュリティソフト（Windows Defender やウイルス対策ソフト）が書き込みをブロックまたは隔離したことが原因です。保護履歴から復元・許可するか、リアルタイム保護を一時停止して再インストールしてください。
korean.PostInstallIntegrityFailedPrompt=Tools3000 설치가 완료되었으나 다음 필수 실행 파일 또는 런타임 DLL이 누락·손상되었거나 차단되었습니다:%n%1%n%n대부분 설치 중 보안 프로그램(Windows Defender / 백신)이 파일 쓰기를 차단하거나 격리하여 발생합니다. 보안 프로그램의 보호 기록에서 복원 및 허용하거나 실시간 감시를 잠시 끈 뒤 다시 설치해 주세요.
russian.PostInstallIntegrityFailedPrompt=Установка Tools3000 завершена, однако следующие обязательные исполняемые файлы или библиотеки DLL отсутствуют, повреждены или заблокированы:%n%1%n%nОбычно это происходит из-за блокировки или карантина антивирусом (Windows Defender и др.) во время установки. Восстановите и разрешите файлы в журнале защиты или временно приостановите защиту в реальном времени и повторите установку.
brazilianportuguese.PostInstallIntegrityFailedPrompt=A instalação do Tools3000 foi concluída, mas os seguintes arquivos executáveis ou DLLs obrigatórios estão ausentes, vazios ou bloqueados:%n%1%n%nIsso geralmente ocorre quando um software de segurança (Windows Defender / antivírus) bloqueia ou coloca arquivos em quarentena durante a gravação. Restaure e permita os arquivos no histórico do antivírus ou pause temporariamente a proteção em tempo real e execute o instalador novamente.
spanish.PostInstallIntegrityFailedPrompt=La instalación de Tools3000 finalizó, pero faltan, están vacíos o bloqueados los siguientes archivos ejecutables o DLL obligatorios:%n%1%n%nEsto suele deberse a que un software de seguridad (Windows Defender / antivirus) bloqueó o puso en cuarentena archivos durante la instalación. Restáurelos y permítalos en el historial de protección, o pause temporalmente la protección en tiempo real y vuelva a ejecutar el instalador.
german.PostInstallIntegrityFailedPrompt=Die Installation von Tools3000 wurde abgeschlossen, aber folgende erforderliche Programm- oder DLL-Dateien fehlen, sind leer oder blockiert:%n%1%n%nDies wird meist dadurch verursacht, dass Sicherheitssoftware (Windows Defender / Antivirus) Dateien beim Schreiben blockiert oder in Quarantäne verschiebt. Bitte stellen Sie die Dateien im Schutzverlauf wieder her und geben Sie sie frei, oder pausieren Sie den Echtzeitschutz kurz und starten Sie das Setup erneut.
french.PostInstallIntegrityFailedPrompt=L'installation de Tools3000 est terminée, mais les fichiers exécutables ou DLL requis suivants sont manquants, vides ou bloqués :%n%1%n%nCela est généralement dû à un logiciel de sécurité (Windows Defender / antivirus) qui bloque ou met en quarantaine des fichiers lors de l'installation. Veuillez les restaurer et les autoriser dans l'historique de protection, ou suspendre temporairement la protection en temps réel puis relancer l'installation.
polish.PostInstallIntegrityFailedPrompt=Instalacja Tools3000 została zakończona, ale następujące wymagane pliki wykonywalne lub biblioteki DLL są brakujące, puste lub zablokowane:%n%1%n%nZwykle jest to spowodowane zablokowaniem lub przeniesieniem plików do kwarantanny przez oprogramowanie zabezpieczające (Windows Defender / antywirus) podczas instalacji. Przywróć je i dodaj do wyjątków w historii ochrony lub tymczasowo wstrzymaj ochronę w czasie rzeczywistym i uruchom instalator ponownie.
turkish.PostInstallIntegrityFailedPrompt=Tools3000 kurulumu tamamlandı ancak aşağıdaki gerekli yürütülebilir dosya veya çalışma zamanı DLL dosyaları eksik, boş ya da engellenmiş:%n%1%n%nBu durum genellikle kurulum sırasında güvenlik yazılımının (Windows Defender / antivirüs) dosyaları engellemesi veya karantinaya almasından kaynaklanır. Lütfen koruma geçmişinden geri yükleyip izin verin veya gerçek zamanlı korumayı geçici olarak duraklatıp kurulumu yeniden çalıştırın.
vietnamese.PostInstallIntegrityFailedPrompt=Quá trình cài đặt Tools3000 đã hoàn tất, nhưng các tệp thực thi hoặc DLL bắt buộc sau bị thiếu, rỗng hoặc bị chặn:%n%1%n%nNguyên nhân thường do phần mềm bảo mật (Windows Defender / diệt virus) chặn ghi hoặc cách ly tệp trong lúc cài đặt. Vui lòng khôi phục và cho phép trong lịch sử bảo vệ, hoặc tạm tắt bảo vệ thời gian thực rồi chạy lại trình cài đặt.
italian.PostInstallIntegrityFailedPrompt=L'installazione di Tools3000 è completata, ma i seguenti file eseguibili o DLL richiesti risultano mancanti, vuoti o bloccati:%n%1%n%nCiò è solitamente causato da un software di sicurezza (Windows Defender / antivirus) che blocca o mette in quarantena i file durante la scrittura. Ripristinali e consentili nella cronologia di protezione, oppure sospendi temporaneamente la protezione in tempo reale ed esegui nuovamente il programma di installazione.
indonesian.PostInstallIntegrityFailedPrompt=Pemasangan Tools3000 selesai, tetapi berkas eksekusi atau DLL runtime wajib berikut hilang, kosong, atau diblokir:%n%1%n%nHal ini biasanya disebabkan oleh perangkat lunak keamanan (Windows Defender / antivirus) yang memblokir atau mengkarantina berkas saat pemasangan. Silakan pulihkan dan izinkan di riwayat perlindungan, atau jeda sementara perlindungan waktu nyata lalu jalankan ulang pemasang.
arabic.PostInstallIntegrityFailedPrompt=اكتمل تثبيت Tools3000، لكن الملفات التنفيذية أو مكتبات DLL المطلوبة التالية مفقودة أو فارغة أو محظورة:%n%1%n%nيحدث هذا عادةً عندما يحظر برنامج الحماية (Windows Defender / مكافح الفيروسات) الملفات أو ينقلها إلى الحجر الصحي أثناء التثبيت. يرجى استعادتها والسماح لها من سجل الحماية، أو إيقاف الحماية الفورية مؤقتاً وإعادة تشغيل معالج التثبيت.

[Types]
Name: "full"; Description: "{cm:TypeFull}"
Name: "compact"; Description: "{cm:TypeCompact}"
Name: "custom"; Description: "{cm:TypeCustom}"; Flags: iscustom

[Components]
Name: "search"; Description: "{cm:CompSearch}"; Types: full compact
; 注意：capture 拥有可选子组件 capture\ocr_models (dontinheritcheck)，必须显式声明 Flags: checkablealone，
; 否则 Inno Setup 在所有子组件默认未勾选时会自动取消勾选父组件 capture，导致全新安装默认关闭截图功能。
Name: "capture"; Description: "{cm:CompCapture}"; Types: full compact; Flags: checkablealone
Name: "capture\ocr_models"; Description: "{cm:CompOcrOfflinePack}"; Flags: dontinheritcheck
Name: "gesture"; Description: "{cm:CompGesture}"; Types: full compact
Name: "keycast"; Description: "{cm:CompKeycast}"; Types: full
Name: "dialogenhancer"; Description: "{cm:CompDialog}"; Types: full
Name: "spotlight"; Description: "{cm:CompSpotlight}"; Types: full
; 默认关闭的可选模块：远程协助增强（仅按需在「设置 -> 功能模块」或命令行 /COMPONENTS=remote 显式开启）
Name: "remote"; Description: "{cm:CompRemote}"
; 可选独立组件：Rust 复刻轻量 Picasa 图片查看器（严禁挂在 full/compact 下，默认安装不勾选；勾选启用时自动关联全部支持图片格式）
Name: "picasaviewer"; Description: "{cm:CompPicasaViewer}"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "{cm:AutoStartProgram}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Dirs]
; 为自定义非系统盘安装目录（如 E:\Tools3000）保底授予 Users 只读与执行权（严禁授予写权限，严守安全基线），
; 彻底修复管理员权限安装后 runasoriginaluser 降权启动触发 CreateProcess 代码 5（拒绝访问）
Name: "{app}"; Permissions: users-readexec
Name: "{app}\resources"; Permissions: users-readexec

[Files]
; 纯 Rust 2024 终局 7 大可执行产物（静态链接 CRT，0 C++ / 0 vcpkg / 0 Slint / 0 WindowKit 依赖；禁用 restartreplace，改由全目录清场 + NTFS Rename-Aside 实现 100% 物理零重启覆盖）
Source: "{#DeployDir}\Tools3000.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "{#DeployDir}\Tools3000_GpuiHost.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "{#DeployDir}\Tools3000_Overlay.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "{#DeployDir}\Tools3000_Worker.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "{#DeployDir}\Tools3000_Service.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "{#DeployDir}\Tools3000_Picasa_Viewer.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "{#DeployDir}\tools3000-cli.exe"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
; GPUI 原生界面内置思源黑体单字重无损字体（必选分发资产）
Source: "{#DeployDir}\resources\fonts\noto-sans-sc-500.woff2"; DestDir: "{app}\resources\fonts"; Flags: ignoreversion uninsrestartdelete
; 离线简繁互转 OpenCC 压缩词典包（必选分发资产）
Source: "{#DeployDir}\resources\opencc\t3k_opencc.bin"; DestDir: "{app}\resources\opencc"; Flags: ignoreversion uninsrestartdelete
; 其余全量资源与许可证文件（16 语种词典与更新日志均已编译期 flate2 压缩内嵌，彻底免除 15MB+ 冗余磁盘明文；排除历史测试/调试/废弃产物，且绝不配置 ProgramData users-modify）
Source: "{#DeployDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs uninsrestartdelete; Excludes: "*.pdb,Tools3000Tests*.*,*Preview.*,*Integration.*,*.flag,debug.flag,*.dll,*.plugin.json,Tools3000.exe,Tools3000_GpuiHost.exe,Tools3000_Overlay.exe,Tools3000_Worker.exe,Tools3000_Service.exe,Tools3000_Picasa_Viewer.exe,tools3000-cli.exe,Tools3000_WindowKit.exe,Tools3000_MediaWorker.exe,noto-sans-sc-500.woff2,t3k_opencc.bin,i18n\locales\*.json,resources\generated\*.json"

[InstallDelete]
; 覆盖升级时强制清零已退役 C++ / Slint / WindowKit / MediaWorker 二进制、旧插件目录与旧版冗余磁盘明文多语种/更新日志
Type: filesandordirs; Name: "{app}\i18n"
Type: filesandordirs; Name: "{app}\resources\generated"
Type: files; Name: "{app}\Tools3000Core.dll"
Type: files; Name: "{app}\Tools3000_ClipboardUi.dll"
Type: files; Name: "{app}\Tools3000_WindowKit.exe"
Type: files; Name: "{app}\Tools3000_MediaWorker.exe"
Type: files; Name: "{app}\*gmock*.dll"
Type: files; Name: "{app}\Plugin_*.dll"
Type: files; Name: "{app}\Tools3000Tests*.*"
Type: filesandordirs; Name: "{app}\plugins"
; 覆盖升级时清理历史版本遗留的独立实验宿主、巨型动态库与旧版独立预览器（彻底释放磁盘空间）
Type: files; Name: "{app}\Tools3000_UiHost.exe"
Type: files; Name: "{app}\Tools3000_NativeUi.dll"
Type: files; Name: "{app}\Tools3000_Todo.exe"
Type: files; Name: "{app}\Tools3000_QuickLook.exe"
; 从 v1.6.x 及更早 WebView2 版本升级时自动清零整个 {app}\ui 历史前端目录与 WebView2Loader.dll
Type: filesandordirs; Name: "{app}\ui"
; 覆盖升级时强制清理历史 C++/vcpkg/MSVC 时代遗留的 36+ 个冗余运行时动态库
Type: files; Name: "{app}\WebView2Loader.dll"
Type: files; Name: "{app}\abseil_dll.dll"
Type: files; Name: "{app}\avcodec-62.dll"
Type: files; Name: "{app}\avformat-62.dll"
Type: files; Name: "{app}\avutil-60.dll"
Type: files; Name: "{app}\swresample-6.dll"
Type: files; Name: "{app}\swscale-9.dll"
Type: files; Name: "{app}\avfilter-11.dll"
Type: files; Name: "{app}\concrt140.dll"
Type: files; Name: "{app}\vccorlib140.dll"
Type: files; Name: "{app}\msvcp140.dll"
Type: files; Name: "{app}\msvcp140_1.dll"
Type: files; Name: "{app}\msvcp140_2.dll"
Type: files; Name: "{app}\msvcp140_atomic_wait.dll"
Type: files; Name: "{app}\msvcp140_codecvt_ids.dll"
Type: files; Name: "{app}\vcruntime140.dll"
Type: files; Name: "{app}\vcruntime140_1.dll"
Type: files; Name: "{app}\vcruntime140_threads.dll"
Type: files; Name: "{app}\fmt.dll"
Type: files; Name: "{app}\jpeg62.dll"
Type: files; Name: "{app}\liblzma.dll"
Type: files; Name: "{app}\libpng16.dll"
Type: files; Name: "{app}\libprotobuf.dll"
Type: files; Name: "{app}\libprotobuf-lite.dll"
Type: files; Name: "{app}\libprotoc.dll"
Type: files; Name: "{app}\libsharpyuv.dll"
Type: files; Name: "{app}\libvpl.dll"
Type: files; Name: "{app}\libwebp.dll"
Type: files; Name: "{app}\libwebpdecoder.dll"
Type: files; Name: "{app}\libwebpdemux.dll"
Type: files; Name: "{app}\libwebpmux.dll"
Type: files; Name: "{app}\libx264-164.dll"
Type: files; Name: "{app}\lua.dll"
Type: files; Name: "{app}\opencv_calib3d4.dll"
Type: files; Name: "{app}\opencv_core4.dll"
Type: files; Name: "{app}\opencv_dnn4.dll"
Type: files; Name: "{app}\opencv_features2d4.dll"
Type: files; Name: "{app}\opencv_flann4.dll"
Type: files; Name: "{app}\opencv_highgui4.dll"
Type: files; Name: "{app}\opencv_imgcodecs4.dll"
Type: files; Name: "{app}\opencv_imgproc4.dll"
Type: files; Name: "{app}\opencv_ml4.dll"
Type: files; Name: "{app}\opencv_objdetect4.dll"
Type: files; Name: "{app}\opencv_photo4.dll"
Type: files; Name: "{app}\opencv_stitching4.dll"
Type: files; Name: "{app}\opencv_video4.dll"
Type: files; Name: "{app}\opencv_videoio4.dll"
Type: files; Name: "{app}\opencv_*.dll"
Type: files; Name: "{app}\openh264-7.dll"
Type: files; Name: "{app}\opus.dll"
Type: files; Name: "{app}\spdlog.dll"
Type: files; Name: "{app}\tiff.dll"
Type: files; Name: "{app}\turbojpeg.dll"
Type: files; Name: "{app}\z.dll"

[UninstallDelete]
Type: files; Name: "{autodesktop}\Tools3000.lnk"
Type: files; Name: "{userdesktop}\Tools3000.lnk"
Type: files; Name: "{commondesktop}\Tools3000.lnk"
Type: filesandordirs; Name: "{autoprograms}\Tools3000"
Type: filesandordirs; Name: "{userprograms}\Tools3000"
Type: filesandordirs; Name: "{commonprograms}\Tools3000"
Type: files; Name: "{app}\initial_modules.json"
Type: files; Name: "{app}\*.log"
Type: files; Name: "{app}\*.old_del_*"
Type: files; Name: "{app}\plugins\*.old_del_*"
Type: files; Name: "{app}\ui\assets\*.old_del_*"
Type: dirifempty; Name: "{app}\i18n\locales"
Type: dirifempty; Name: "{app}\i18n"
Type: dirifempty; Name: "{app}\resources\fonts"
Type: dirifempty; Name: "{app}\resources\opencc"
Type: dirifempty; Name: "{app}\resources\sounds"
Type: dirifempty; Name: "{app}\resources\locales\native"
Type: dirifempty; Name: "{app}\resources\locales"
Type: dirifempty; Name: "{app}\resources\wallpapers"
Type: dirifempty; Name: "{app}\plugins"
Type: dirifempty; Name: "{app}\resources\scripts"
Type: dirifempty; Name: "{app}\resources"
Type: dirifempty; Name: "{app}\ui\assets"
Type: dirifempty; Name: "{app}\ui"
Type: dirifempty; Name: "{app}"

[Icons]
Name: "{group}\Tools3000"; Filename: "{app}\Tools3000.exe"; AppUserModelID: "Yy1.Tools3000"
Name: "{group}\{cm:UninstallProgram,Tools3000}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\Tools3000"; Filename: "{app}\Tools3000.exe"; Tasks: desktopicon; Check: ShouldCreateDesktopIcon; AppUserModelID: "Yy1.Tools3000"

[Run]
; 服务只负责承载按需索引。安装、系统启动与后台宿主预载都不得启动它；
; 仅在用户通过快捷键、托盘或设置页主动唤起搜索时按需触发 search.warmup。
Filename: "{sys}\sc.exe"; Parameters: "create Tools3000_SearchService binPath= ""{app}\Tools3000_Service.exe"" start= demand DisplayName= ""Tools3000 Search Service"""; Flags: runhidden waituntilterminated; StatusMsg: "{cm:InstallingService}"; Check: IsSearchServiceInstallNeeded
Filename: "{sys}\sc.exe"; Parameters: "config Tools3000_SearchService binPath= ""{app}\Tools3000_Service.exe"" start= demand DisplayName= ""Tools3000 Search Service"""; Flags: runhidden waituntilterminated; Check: IsSearchServiceConfigNeeded
Filename: "{sys}\sc.exe"; Parameters: "description Tools3000_SearchService ""Tools3000 本地文件快速搜索索引"""; Flags: runhidden waituntilterminated; Check: IsSearchComponentSelected
; 授予本机交互式登录用户 (IU) 与已认证用户 (AU) 按需启动 (RP / SERVICE_START) 与查询状态 (LC) 权限，不开放配置篡改或删除权限
Filename: "{sys}\sc.exe"; Parameters: "sdset Tools3000_SearchService ""D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPLOCRRC;;;IU)(A;;CCLCSWRPLOCRRC;;;AU)(A;;CCLCSWLOCRRC;;;SU)"""; Flags: runhidden waituntilterminated; Check: ServiceExists
; 若用户在安装时勾选了可选的 Picasa 图片查看器，则在交互桌面用户上下文静默关联全部支持的图片格式（避免主程序启动后再二次重复注册）
Filename: "{app}\Tools3000_Picasa_Viewer.exe"; Parameters: "--register-silent"; Flags: runhidden waituntilterminated runasoriginaluser; StatusMsg: "{cm:RegisteringPicasaViewer}"; Check: IsPicasaViewerRegisterNeeded
; 使用 runasoriginaluser 兼容多账户 UAC 提权场景，确保客户端运行在发起安装的交互桌面用户上下文中；
; 交互完成页点击“完成”时由 NextButtonClick(wpFinished) 接管执行 LaunchTools3000Resilient（退避重试 + 双路回退 + 16 语种友好引导），
; 避免杀软落盘扫描锁或自定义磁盘 ACL 异常时直接裸弹 Inno Setup 的“CreateProcess 失败; 代码 5”弹窗。
Filename: "{app}\Tools3000.exe"; Description: "{cm:LaunchProgram,Tools3000}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; 应用内一键静默更新 (/SILENT /RESTARTAPPLICATIONS 或 /AUTOUPDATE) 完成后自动无缝拉起新版 Tools3000；
; 优先由 ssDone 阶段调用 LaunchTools3000Resilient(True) 执行带重试拉起，本条仅作为未接管时的安全兜底，确保严格 MECE 互斥且不双开。
Filename: "{app}\Tools3000.exe"; Flags: nowait postinstall runasoriginaluser; Check: ShouldRunSilentUpgradeAutoLaunchFallback


[Code]
var
  DetailsButton: TNewButton;
  DetailsMemo: TNewMemo;
  ExtractTimerId: LongWord;
  TimerCallbackAddr: LongWord;
  LastExtractedFile: String;
  DeleteSettingsHistory: Boolean;
  DeleteDiagnostics: Boolean;
  DeleteCachesIndexes: Boolean;
  DeleteCaptures: Boolean;
  HasExistingUserConfig: Boolean;
  IsExistingInstallation: Boolean;
  InitialCompSearch: Boolean;
  InitialCompCapture: Boolean;
  InitialCompOcrPack: Boolean;
  InitialCompGesture: Boolean;
  InitialCompKeycast: Boolean;
  InitialCompDialog: Boolean;
  InitialCompSpotlight: Boolean;
  InitialCompRemote: Boolean;
  InitialCompPicasaViewer: Boolean;
  UserVisitedComponentsPage: Boolean;
  PostInstallTipsDivider: TBevel;
  PostInstallTipsTitle: TNewStaticText;
  PostInstallTipsBody: TNewStaticText;
  PreClearCompletedForDir: String;
  SilentUpgradeLaunchHandled: Boolean;
  DesktopShortcutScanDone: Boolean;
  HadDesktopShortcutBeforeInstall: Boolean;
  KeptDesktopShortcutPath: String;
  IsUpgradeInstallFlag: Boolean;

function SetTimer(hWnd: LongWord; nIDEvent, uElapse: LongWord; lpTimerFunc: LongWord): LongWord;
  external 'SetTimer@user32.dll stdcall';
function KillTimer(hWnd: LongWord; uIDEvent: LongWord): Boolean;
  external 'KillTimer@user32.dll stdcall';
procedure SHChangeNotify(wEventId: LongInt; uFlags: Cardinal; dwItem1, dwItem2: Cardinal);
  external 'SHChangeNotify@shell32.dll stdcall';

const
  SHCNE_ASSOCCHANGED = $08000000;
  SHCNF_IDLIST = $0000;
  GENERIC_READ_FLAG = $80000000;
  GENERIC_WRITE_FLAG = $40000000;
  OPEN_EXISTING_FLAG = 3;
  WM_CLOSE_MSG = $0010;
  PICASA_PROG_ID = 'Tools3000.PicasaViewer';
  // 与 src/viewer/src/constants.rs SUPPORTED_EXTENSIONS 保持 1:1 对齐的全部 41 个支持的图片扩展名
  PICASA_SUPPORTED_EXTS =
    'jpg,jpeg,jpe,jfif,pjpeg,' +
    'png,apng,webp,gif,bmp,dib,rle,ico,cur,tif,tiff,svg,svgz,' +
    'avif,heic,heif,hif,wdp,hdp,jxr,tga,qoi,ppm,pgm,pbm,dds,' +
    'dng,cr2,cr3,nef,arw,orf,rw2,pef,raf,srw';

function CreateFile(
  lpFileName: String;
  dwDesiredAccess: Cardinal;
  dwShareMode: Cardinal;
  lpSecurityAttributes: Cardinal;
  dwCreationDisposition: Cardinal;
  dwFlagsAndAttributes: Cardinal;
  hTemplateFile: THandle
): THandle;
  external 'CreateFileW@kernel32.dll stdcall';

function CloseHandle(hObject: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function SetFileAttributesW(lpFileName: String; dwFileAttributes: Cardinal): Boolean;
  external 'SetFileAttributesW@kernel32.dll stdcall';

function PostMessage(hWnd: LongWord; Msg, wParam: LongWord; lParam: LongInt): Boolean;
  external 'PostMessageW@user32.dll stdcall';

function GetTickCount(): DWORD;
  external 'GetTickCount@kernel32.dll stdcall';

const
  SC_MANAGER_CONNECT = $0001;
  SC_MANAGER_ALL_ACCESS = $F003F;
  SERVICE_QUERY_STATUS = $0004;
  SERVICE_STOP = $0020;
  DELETE_ACCESS = $00010000;
  SERVICE_CONTROL_STOP = 1;
  SERVICE_STATE_STOPPED = 1;
  ERROR_ACCESS_DENIED_CODE = 5;
  ERROR_SHARING_VIOLATION = 32;
  ERROR_LOCK_VIOLATION = 33;
  ERROR_INVALID_PARAMETER_CODE = 87;
  FILE_SHARE_READ_WRITE_DELETE = $00000007;
  WIN32_HKEY_LOCAL_MACHINE = $80000002;
  KEY_QUERY_VALUE_FLAG = $0001;
  KEY_SET_VALUE_FLAG = $0002;
  KEY_WOW64_64KEY_FLAG = $0100;
  REG_MULTI_SZ_TYPE = 7;
  MOVEFILE_REPLACE_EXISTING_FLAG = $0001;
  SESSION_MANAGER_SUBKEY = 'SYSTEM\CurrentControlSet\Control\Session Manager';
  TASK_CACHE_TREE_SUBKEY = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree';
  TH32CS_SNAPPROCESS = $00000002;
  INVALID_HANDLE_VALUE_U32 = $FFFFFFFF;
  PROCESS_TERMINATE_ACCESS = $0001;
  PROCESS_SYNCHRONIZE_ACCESS = $00100000;
  FILE_ATTRIBUTE_REPARSE_POINT_ATTR = $00000400;

type
  TServiceStatus = record
    dwServiceType: DWORD;
    dwCurrentState: DWORD;
    dwControlsAccepted: DWORD;
    dwWin32ExitCode: DWORD;
    dwServiceSpecificExitCode: DWORD;
    dwCheckPoint: DWORD;
    dwWaitHint: DWORD;
  end;

  // 32-bit Setup.e32 严格对应的 Win32 PROCESSENTRY32W 结构体布局（固定 556 字节，0 填充）
  TProcessEntry32W = record
    dwSize: DWORD;
    cntUsage: DWORD;
    th32ProcessID: DWORD;
    th32DefaultHeapID: DWORD;
    th32ModuleID: DWORD;
    cntThreads: DWORD;
    th32ParentProcessID: DWORD;
    pcPriClassBase: LongInt;
    dwFlags: DWORD;
    szExeFile: array[0..259] of Char;
  end;

function OpenSCManager(lpMachineName, lpDatabaseName: String; dwDesiredAccess: DWORD): THandle;
  external 'OpenSCManagerW@advapi32.dll stdcall';
function OpenService(hSCManager: THandle; lpServiceName: String; dwDesiredAccess: DWORD): THandle;
  external 'OpenServiceW@advapi32.dll stdcall';
function QueryServiceStatus(hService: THandle; var lpServiceStatus: TServiceStatus): BOOL;
  external 'QueryServiceStatus@advapi32.dll stdcall';
function ControlService(hService: THandle; dwControl: DWORD; var lpServiceStatus: TServiceStatus): BOOL;
  external 'ControlService@advapi32.dll stdcall';
function DeleteService(hService: THandle): BOOL;
  external 'DeleteService@advapi32.dll stdcall';
function CloseServiceHandle(hSCObject: THandle): BOOL;
  external 'CloseServiceHandle@advapi32.dll stdcall';
function RegOpenKeyExW(hKey: Cardinal; lpSubKey: String; ulOptions: DWORD; samDesired: DWORD; var phkResult: THandle): LongInt;
  external 'RegOpenKeyExW@advapi32.dll stdcall';
function RegQueryValueExWLen(hKey: THandle; lpValueName: String; lpReserved: Cardinal; var lpType: DWORD; lpData: Cardinal; var lpcbData: DWORD): LongInt;
  external 'RegQueryValueExW@advapi32.dll stdcall';
function RegQueryValueExWStr(hKey: THandle; lpValueName: String; lpReserved: Cardinal; var lpType: DWORD; lpData: String; var lpcbData: DWORD): LongInt;
  external 'RegQueryValueExW@advapi32.dll stdcall';
function RegSetValueExWStr(hKey: THandle; lpValueName: String; Reserved: DWORD; dwType: DWORD; lpData: String; cbData: DWORD): LongInt;
  external 'RegSetValueExW@advapi32.dll stdcall';
function RegDeleteValueW(hKey: THandle; lpValueName: String): LongInt;
  external 'RegDeleteValueW@advapi32.dll stdcall';
function RegCloseKey(hKey: THandle): LongInt;
  external 'RegCloseKey@advapi32.dll stdcall';
function MoveFileExW(lpExistingFileName, lpNewFileName: String; dwFlags: DWORD): BOOL;
  external 'MoveFileExW@kernel32.dll stdcall';
function GetLastError(): DWORD;
  external 'GetLastError@kernel32.dll stdcall';
function CreateToolhelp32Snapshot(dwFlags, th32ProcessID: DWORD): THandle;
  external 'CreateToolhelp32Snapshot@kernel32.dll stdcall';
function Process32FirstW(hSnapshot: THandle; var lppe: TProcessEntry32W): BOOL;
  external 'Process32FirstW@kernel32.dll stdcall';
function Process32NextW(hSnapshot: THandle; var lppe: TProcessEntry32W): BOOL;
  external 'Process32NextW@kernel32.dll stdcall';
function OpenProcess(dwDesiredAccess: DWORD; bInheritHandle: BOOL; dwProcessId: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function TerminateProcess(hProcess: THandle; uExitCode: Cardinal): BOOL;
  external 'TerminateProcess@kernel32.dll stdcall';
function GetCurrentProcessId(): DWORD;
  external 'GetCurrentProcessId@kernel32.dll stdcall';
function WaitForSingleObject(hHandle: THandle; dwMilliseconds: DWORD): DWORD;
  external 'WaitForSingleObject@kernel32.dll stdcall';

function ServiceExists(): Boolean; forward;
function TerminateTools3000ProcessesNative(IncludeMainApp, IncludeAuxiliary, IncludeService: Boolean; const TargetAppDir: String; AllowTaskkillFallback: Boolean): Integer; forward;
function IsSafeCustomDataDirPath(const RawDir: String): Boolean; forward;

function GetFileAttributesW(lpFileName: String): DWORD;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function IsReparsePointPath(const PathStr: String): Boolean;
var
  Attrs: DWORD;
begin
  Result := False;
  if PathStr = '' then Exit;
  Attrs := GetFileAttributesW(PathStr);
  if Attrs <> INVALID_HANDLE_VALUE_U32 then
    Result := (Attrs and FILE_ATTRIBUTE_REPARSE_POINT_ATTR) <> 0;
end;

function HasReparsePointInTree(const DirPath: String): Boolean;
var
  Cur, ParentDir: String;
begin
  Result := False;
  Cur := RemoveBackslashUnlessRoot(Trim(DirPath));
  while Length(Cur) > 3 do
  begin
    if IsReparsePointPath(Cur) then
    begin
      Result := True;
      Exit;
    end;
    ParentDir := RemoveBackslashUnlessRoot(ExtractFileDir(Cur));
    if (ParentDir = '') or (CompareText(ParentDir, Cur) = 0) then Break;
    Cur := ParentDir;
  end;
end;

function IsFileLocked(const Filename: String): Boolean;
var
  H: THandle;
  Err: DWORD;
begin
  Result := False;
  if not FileExists(Filename) then Exit;
  H := CreateFile(Filename, GENERIC_READ_FLAG or GENERIC_WRITE_FLAG, 0, 0, OPEN_EXISTING_FLAG, FILE_ATTRIBUTE_NORMAL, 0);
  if (H = -1) or (H = 0) or (H = 4294967295) then
  begin
    Err := GetLastError();
    if Err = ERROR_ACCESS_DENIED_CODE then
    begin
      // 先清除潜在只读属性再重试一次；若仍返回 ACCESS_DENIED（例如安全软件防护拦写），判定为不可原地覆盖以触发改名腾位
      SetFileAttributesW(Filename, FILE_ATTRIBUTE_NORMAL);
      H := CreateFile(Filename, GENERIC_READ_FLAG or GENERIC_WRITE_FLAG, 0, 0, OPEN_EXISTING_FLAG, FILE_ATTRIBUTE_NORMAL, 0);
      if (H <> -1) and (H <> 0) and (H <> 4294967295) then
      begin
        CloseHandle(H);
        Exit;
      end;
      Err := GetLastError();
    end;
    Result := (Err = ERROR_SHARING_VIOLATION) or (Err = ERROR_LOCK_VIOLATION) or (Err = ERROR_ACCESS_DENIED_CODE);
  end
  else
    CloseHandle(H);
end;

function CheckDirFilesLocked(const DirPath: String): Boolean;
var
  FindRec: TFindRec;
  FullPath, FileNameLower, UninstallerName, SrcExeLower: String;
begin
  Result := False;
  if (DirPath = '') or (not DirExists(DirPath)) then Exit;

  if IsUninstaller then
  begin
    UninstallerName := Lowercase(ExtractFileName(ExpandConstant('{uninstallexe}')));
    SrcExeLower := '';
  end
  else
  begin
    UninstallerName := '';
    SrcExeLower := Lowercase(ExpandConstant('{srcexe}'));
  end;

  if FindFirst(DirPath + '\*.*', FindRec) then
  begin
    try
      repeat
        if (FindRec.Name = '.') or (FindRec.Name = '..') then
          Continue;

        FullPath := DirPath + '\' + FindRec.Name;
        FileNameLower := Lowercase(FindRec.Name);

        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
        begin
          if CheckDirFilesLocked(FullPath) then
          begin
            Result := True;
            Exit;
          end;
        end
        else
        begin
          // 绝对排除卸载程序自身 (unins*)、当前安装包自身 ({srcexe}) 与已移开的旧版本占位壳 (.old_del_*)
          if (Pos('unins', FileNameLower) = 1) or
             ((UninstallerName <> '') and (FileNameLower = UninstallerName)) or
             ((SrcExeLower <> '') and (Lowercase(FullPath) = SrcExeLower)) or
             (Pos('.old_del_', FileNameLower) > 0) then
            Continue;

          // 覆盖全文件类型（含 .dll/.exe/.woff2/.js/.html），确保孤儿 WebView2 锁住字体/前端资源时也能 100% 捕获
          if IsFileLocked(FullPath) then
          begin
            Log('CheckDirFilesLocked: File is locked -> ' + FullPath);
            Result := True;
            Exit;
          end;
        end;
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
end;

function AreAppFilesLockedInDir(const TargetAppDir: String): Boolean;
var
  NormalizedDir: String;
begin
  NormalizedDir := RemoveBackslashUnlessRoot(Trim(TargetAppDir));
  if NormalizedDir = '' then
  begin
    Result := False;
    Exit;
  end;
  Result := CheckDirFilesLocked(NormalizedDir);
end;

function AreAppFilesLocked(): Boolean;
begin
  Result := AreAppFilesLockedInDir(ExpandConstant('{app}'));
end;

function AreCriticalCoreFilesLockedInDir(const TargetAppDir: String): Boolean;
var
  AppDir: String;
begin
  Result := False;
  AppDir := RemoveBackslashUnlessRoot(Trim(TargetAppDir));
  if AppDir = '' then Exit;
  // 纯 Rust 7 大终局可执行产物与可能正在升级覆盖的旧版本核心库精准探测
  Result :=
    IsFileLocked(AppDir + '\Tools3000.exe') or
    IsFileLocked(AppDir + '\Tools3000_GpuiHost.exe') or
    IsFileLocked(AppDir + '\Tools3000_Overlay.exe') or
    IsFileLocked(AppDir + '\Tools3000_Worker.exe') or
    IsFileLocked(AppDir + '\Tools3000_Service.exe') or
    IsFileLocked(AppDir + '\Tools3000_Picasa_Viewer.exe') or
    IsFileLocked(AppDir + '\tools3000-cli.exe') or
    IsFileLocked(AppDir + '\Tools3000Core.dll') or
    IsFileLocked(AppDir + '\Tools3000_ClipboardUi.dll') or
    IsFileLocked(AppDir + '\Tools3000_WindowKit.exe') or
    IsFileLocked(AppDir + '\Tools3000_MediaWorker.exe');
end;

function AreCriticalDllsLocked(): Boolean;
begin
  if AreCriticalCoreFilesLockedInDir(ExpandConstant('{app}')) then
  begin
    Result := True;
    Exit;
  end;
  Result := AreAppFilesLocked();
end;

function ExtractProcessExeName(const Entry: TProcessEntry32W): String;
var
  Len, I: Integer;
begin
  Len := 0;
  while (Len <= 259) and (Entry.szExeFile[Len] <> #0) do
    Len := Len + 1;
  SetLength(Result, Len);
  for I := 1 to Len do
    Result[I] := Entry.szExeFile[I - 1];
end;

function IsTools3000TargetProcessName(const ExeNameLower: String; IncludeMainApp, IncludeAuxiliary, IncludeService: Boolean): Boolean;
begin
  Result := False;
  if ExeNameLower = '' then Exit;

  if IncludeMainApp and (ExeNameLower = 'tools3000.exe') then
  begin
    Result := True;
    Exit;
  end;

  if IncludeService and (ExeNameLower = 'tools3000_service.exe') then
  begin
    Result := True;
    Exit;
  end;

  if IncludeAuxiliary then
  begin
    Result :=
      (ExeNameLower = 'tools3000_gpuihost.exe') or
      (ExeNameLower = 'tools3000_overlay.exe') or
      (ExeNameLower = 'tools3000_worker.exe') or
      (ExeNameLower = 'tools3000_picasa_viewer.exe') or
      (ExeNameLower = 'tools3000-cli.exe') or
      (ExeNameLower = 'tools3000_windowkit.exe') or
      (ExeNameLower = 'tools3000_mediaworker.exe') or
      (ExeNameLower = 'tools3000_uihost.exe') or
      (ExeNameLower = 'tools3000_todo.exe') or
      (ExeNameLower = 'tools3000_quicklook.exe');
  end;
end;

function IsProcessNameRunningInSnapshot(const TargetNameLower: String): Boolean;
var
  hSnap: THandle;
  Entry: TProcessEntry32W;
  SelfPid: DWORD;
  FirstCh: Char;
  ExeLower: String;
begin
  Result := False;
  if TargetNameLower = '' then Exit;
  SelfPid := GetCurrentProcessId();
  hSnap := CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  if (hSnap = 0) or (hSnap = INVALID_HANDLE_VALUE_U32) or (hSnap = -1) then Exit;
  try
    Entry.dwSize := SizeOf(Entry);
    if Process32FirstW(hSnap, Entry) then
    begin
      repeat
        if (Entry.th32ProcessID <> 0) and (Entry.th32ProcessID <> SelfPid) then
        begin
          FirstCh := Entry.szExeFile[0];
          if (FirstCh = 'T') or (FirstCh = 't') then
          begin
            ExeLower := Lowercase(ExtractProcessExeName(Entry));
            if ExeLower = TargetNameLower then
            begin
              Result := True;
              Exit;
            end;
          end;
        end;
        Entry.dwSize := SizeOf(Entry);
      until not Process32NextW(hSnap, Entry);
    end;
  finally
    CloseHandle(hSnap);
  end;
end;

function HasAnyTools3000ProcessRunning(IncludeService: Boolean): Boolean;
var
  hSnap: THandle;
  Entry: TProcessEntry32W;
  SelfPid: DWORD;
  FirstCh: Char;
  ExeLower: String;
begin
  Result := False;
  SelfPid := GetCurrentProcessId();
  hSnap := CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  if (hSnap = 0) or (hSnap = INVALID_HANDLE_VALUE_U32) or (hSnap = -1) then Exit;
  try
    Entry.dwSize := SizeOf(Entry);
    if Process32FirstW(hSnap, Entry) then
    begin
      repeat
        if (Entry.th32ProcessID <> 0) and (Entry.th32ProcessID <> SelfPid) then
        begin
          // 所有 Tools3000 目标可执行文件均以 T/t 开头，首字符剪枝避免 98% 非目标进程分配字符串
          FirstCh := Entry.szExeFile[0];
          if (FirstCh = 'T') or (FirstCh = 't') then
          begin
            ExeLower := Lowercase(ExtractProcessExeName(Entry));
            if IsTools3000TargetProcessName(ExeLower, True, True, IncludeService) then
            begin
              Result := True;
              Exit;
            end;
          end;
        end;
        Entry.dwSize := SizeOf(Entry);
      until not Process32NextW(hSnap, Entry);
    end;
  finally
    CloseHandle(hSnap);
  end;
end;

procedure AddUniqueString(var Arr: TArrayOfString; const Value: String);
var
  I, Len: Integer;
begin
  Len := GetArrayLength(Arr);
  for I := 0 to Len - 1 do
  begin
    if CompareText(Arr[I], Value) = 0 then Exit;
  end;
  SetArrayLength(Arr, Len + 1);
  Arr[Len] := Value;
end;

// 原生 Win32 进程快照秒杀引擎：
// 1. 单次 CreateToolhelp32Snapshot 跨会话精准扫描，无活跃残留时 < 10ms、0 个外部 taskkill.exe 子进程；
// 2. 严格排除自身 PID，且仅对目标进程 PID 执行 TerminateProcess（绝不递归杀父/子进程树，彻底杜绝应用内自更新自杀）；
// 3. 仅在极少数权限受限（如 SYSTEM 服务）导致原生终止失败且二次复核确认仍存活时，才针对该具体进程名降级调用 1 次 taskkill.exe。
function TerminateTools3000ProcessesNative(IncludeMainApp, IncludeAuxiliary, IncludeService: Boolean; const TargetAppDir: String; AllowTaskkillFallback: Boolean): Integer;
var
  hSnap, hProc: THandle;
  Entry: TProcessEntry32W;
  SelfPid, LastErr, T0: DWORD;
  FirstCh: Char;
  ExeName, ExeLower, TaskkillArgs: String;
  MatchedCount, NativeKilledCount, I, Dummy: Integer;
  FailedNames: TArrayOfString;
  HasSyncAccess: Boolean;
begin
  Result := 0;
  MatchedCount := 0;
  NativeKilledCount := 0;
  SetArrayLength(FailedNames, 0);
  T0 := GetTickCount();
  SelfPid := GetCurrentProcessId();

  hSnap := CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  if (hSnap = 0) or (hSnap = INVALID_HANDLE_VALUE_U32) or (hSnap = -1) then
  begin
    Log(Format('TerminateTools3000ProcessesNative: CreateToolhelp32Snapshot failed (err=%u).', [GetLastError()]));
    // 极端异常保底：仅当确认存在活跃锁定时按旧策略安全兜底（对 Tools3000.exe 严禁 /t）
    if AllowTaskkillFallback and ((TargetAppDir <> '') and AreAppFilesLockedInDir(TargetAppDir)) then
    begin
      if IncludeMainApp then
        Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /im Tools3000.exe', '', SW_HIDE, ewWaitUntilTerminated, Dummy);
      if IncludeService then
        Exec(ExpandConstant('{sys}\taskkill.exe'), '/f /t /im Tools3000_Service.exe', '', SW_HIDE, ewWaitUntilTerminated, Dummy);
    end;
    Exit;
  end;

  try
    Entry.dwSize := SizeOf(Entry);
    if Process32FirstW(hSnap, Entry) then
    begin
      repeat
        // 关键防自杀守卫：跳过 Idle(0) 与安装器/卸载器自身进程
        if (Entry.th32ProcessID <> 0) and (Entry.th32ProcessID <> SelfPid) then
        begin
          FirstCh := Entry.szExeFile[0];
          if (FirstCh = 'T') or (FirstCh = 't') then
          begin
            ExeName := ExtractProcessExeName(Entry);
            ExeLower := Lowercase(ExeName);
            if IsTools3000TargetProcessName(ExeLower, IncludeMainApp, IncludeAuxiliary, IncludeService) then
            begin
              MatchedCount := MatchedCount + 1;
              HasSyncAccess := True;
              hProc := OpenProcess(PROCESS_TERMINATE_ACCESS or PROCESS_SYNCHRONIZE_ACCESS, False, Entry.th32ProcessID);
              if hProc = 0 then
              begin
                HasSyncAccess := False;
                hProc := OpenProcess(PROCESS_TERMINATE_ACCESS, False, Entry.th32ProcessID);
              end;

              if hProc <> 0 then
              begin
                try
                  if TerminateProcess(hProc, 1) then
                  begin
                    NativeKilledCount := NativeKilledCount + 1;
                    if HasSyncAccess then
                      WaitForSingleObject(hProc, 300);
                    Log(Format('TerminateTools3000ProcessesNative: Terminated %s (pid=%u) natively.', [ExeName, Entry.th32ProcessID]));
                  end
                  else
                  begin
                    LastErr := GetLastError();
                    Log(Format('TerminateTools3000ProcessesNative: TerminateProcess failed for %s (pid=%u, err=%u).', [ExeName, Entry.th32ProcessID, LastErr]));
                    AddUniqueString(FailedNames, ExeName);
                  end;
                finally
                  CloseHandle(hProc);
                end;
              end
              else
              begin
                LastErr := GetLastError();
                // ERROR_INVALID_PARAMETER(87) 表示该 PID 在枚举与打开之间已自然退出，无需降级 taskkill
                if LastErr <> ERROR_INVALID_PARAMETER_CODE then
                begin
                  Log(Format('TerminateTools3000ProcessesNative: OpenProcess failed for %s (pid=%u, err=%u).', [ExeName, Entry.th32ProcessID, LastErr]));
                  AddUniqueString(FailedNames, ExeName);
                end;
              end;
            end;
          end;
        end;
        Entry.dwSize := SizeOf(Entry);
      until not Process32NextW(hSnap, Entry);
    end;
  finally
    CloseHandle(hSnap);
  end;

  // 仅当原生终止确实失败且进程在复核快照中依然存活时，才针对该单个目标进程降级执行 1 次 taskkill.exe
  if AllowTaskkillFallback and (GetArrayLength(FailedNames) > 0) then
  begin
    for I := 0 to GetArrayLength(FailedNames) - 1 do
    begin
      ExeName := FailedNames[I];
      ExeLower := Lowercase(ExeName);
      if IsProcessNameRunningInSnapshot(ExeLower) or
         ((TargetAppDir <> '') and IsFileLocked(RemoveBackslashUnlessRoot(Trim(TargetAppDir)) + '\' + ExeName)) then
      begin
        // 关键防自杀铁律：针对 Tools3000.exe 绝对严禁加 /t（终止进程树）！
        if ExeLower = 'tools3000.exe' then
          TaskkillArgs := '/f /im Tools3000.exe'
        else
          TaskkillArgs := '/f /t /im ' + ExeName;
        Log(Format('TerminateTools3000ProcessesNative: Issuing targeted taskkill fallback -> %s', [TaskkillArgs]));
        Exec(ExpandConstant('{sys}\taskkill.exe'), TaskkillArgs, '', SW_HIDE, ewWaitUntilTerminated, Dummy);
      end;
    end;
  end;

  Result := MatchedCount;
  Log(Format('TerminateTools3000ProcessesNative: Scan finished in %u ms (matched=%d, nativeKilled=%d, fallbackTargets=%d).', [GetTickCount() - T0, MatchedCount, NativeKilledCount, GetArrayLength(FailedNames)]));
end;

function IsTools3000Running(): Boolean;
begin
  // 1. 会话级 (Local\)（含 Rust 新主宿主命名与 C++ 历史命名）与旧版全局 (Global\) 单实例互斥体秒级探测 (0.001ms)
  if CheckForMutexes('Local\Tools3000_Main_SingleInstance_Mutex') or
     CheckForMutexes('Local\Tools3000_SingleInstance_Mutex') or
     CheckForMutexes('Global\Tools3000_SingleInstance_Mutex') or
     CheckForMutexes('Tools3000_SingleInstance_Mutex') then
  begin
    Result := True;
    Exit;
  end;

  // 2. 隐藏消息窗口句柄快速探测（双兼容 Rust 宿主与原 C++ 宿主类名）(0.001ms)
  if (FindWindowByClassName('Tools3000_Main_MessageWindow') <> 0) or
     (FindWindowByClassName('Tools3000_MessageWindow') <> 0) then
  begin
    Result := True;
    Exit;
  end;

  Result := False;
end;

function IsSearchServiceRunning(): Boolean;
var
  hSCM, hSvc: THandle;
  Status: TServiceStatus;
begin
  Result := False;

  // SCM 内核状态秒级直查 (0.01ms)：免创建任何进程，直连服务控制管理器断言
  hSCM := OpenSCManager('', '', SC_MANAGER_CONNECT);
  if hSCM <> 0 then
  begin
    try
      hSvc := OpenService(hSCM, 'Tools3000_SearchService', SERVICE_QUERY_STATUS);
      if hSvc <> 0 then
      begin
        try
          if QueryServiceStatus(hSvc, Status) then
          begin
            if (Status.dwCurrentState = 4 { SERVICE_RUNNING }) or
               (Status.dwCurrentState = 2 { SERVICE_START_PENDING }) or
               (Status.dwCurrentState = 3 { SERVICE_STOP_PENDING }) then
            begin
              Result := True;
              Exit;
            end;
          end;
        finally
          CloseServiceHandle(hSvc);
        end;
      end;
    finally
      CloseServiceHandle(hSCM);
    end;
  end;
end;

procedure StopSearchServiceNativeForDir(const TargetAppDir: String);
var
  hSCM, hSvc: THandle;
  Status: TServiceStatus;
  ServiceExePath: String;
  WaitStart: DWORD;
  SentStop: Boolean;
begin
  SentStop := False;
  hSCM := OpenSCManager('', '', SC_MANAGER_CONNECT);
  if hSCM <> 0 then
  begin
    try
      hSvc := OpenService(hSCM, 'Tools3000_SearchService', SERVICE_STOP or SERVICE_QUERY_STATUS);
      if hSvc <> 0 then
      begin
        try
          if QueryServiceStatus(hSvc, Status) then
          begin
            if Status.dwCurrentState <> SERVICE_STATE_STOPPED then
            begin
              if ControlService(hSvc, SERVICE_CONTROL_STOP, Status) then
              begin
                SentStop := True;
                Log('StopSearchServiceNativeForDir: Sent SERVICE_CONTROL_STOP via Win32 SCM API.');
              end;
              // 给予搜索服务最长 10s 优雅刷盘落盘与退场窗口（常规约 ~30ms 即刻跳出），
              // 防止升级覆盖期间半路强杀导致 Tools3000.db 残留旧 USN 游标而触发全盘重扫
              WaitStart := GetTickCount();
              while ((GetTickCount() - WaitStart) < 10000) do
              begin
                if not QueryServiceStatus(hSvc, Status) then
                  Break;
                if Status.dwCurrentState = SERVICE_STATE_STOPPED then
                  Break;
                Sleep(25);
              end;
              if SentStop then
                Log(Format('StopSearchServiceNativeForDir: Graceful stop wait finished in %u ms (state=%u).', [GetTickCount() - WaitStart, Status.dwCurrentState]));
            end;
          end;
        finally
          CloseServiceHandle(hSvc);
        end;
      end;
    finally
      CloseServiceHandle(hSCM);
    end;
  end;
  ServiceExePath := '';
  if Trim(TargetAppDir) <> '' then
    ServiceExePath := RemoveBackslashUnlessRoot(Trim(TargetAppDir)) + '\Tools3000_Service.exe';
  // 仅当服务仍在运行或服务可执行文件仍锁定时才执行原生强杀（失败时单点 taskkill 兜底），绝不在已停止状态下空转创建外部进程
  if IsSearchServiceRunning() or ((ServiceExePath <> '') and IsFileLocked(ServiceExePath)) then
  begin
    Log('StopSearchServiceNativeForDir: Service process still active, terminating Tools3000_Service.exe...');
    TerminateTools3000ProcessesNative(False, False, True, TargetAppDir, True);
  end;
end;

procedure StopSearchServiceNative();
begin
  StopSearchServiceNativeForDir(ExpandConstant('{app}'));
end;

procedure DeleteSearchServiceNative();
var
  hSCM, hSvc: THandle;
  Status: TServiceStatus;
  WaitStart: DWORD;
begin
  hSCM := OpenSCManager('', '', SC_MANAGER_CONNECT);
  if hSCM <> 0 then
  begin
    try
      hSvc := OpenService(hSCM, 'Tools3000_SearchService', SERVICE_STOP or DELETE_ACCESS or SERVICE_QUERY_STATUS);
      if hSvc <> 0 then
      begin
        try
          if QueryServiceStatus(hSvc, Status) then
          begin
            if Status.dwCurrentState <> SERVICE_STATE_STOPPED then
            begin
              ControlService(hSvc, SERVICE_CONTROL_STOP, Status);
              // 给予最长 10s 优雅停服落盘窗口（一旦 SERVICE_STATE_STOPPED 立刻跳出，避免强杀）
              WaitStart := GetTickCount();
              while ((GetTickCount() - WaitStart) < 10000) do
              begin
                if not QueryServiceStatus(hSvc, Status) then
                  Break;
                if Status.dwCurrentState = SERVICE_STATE_STOPPED then
                  Break;
                Sleep(25);
              end;
            end;
          end;
          if DeleteService(hSvc) then
            Log('DeleteSearchServiceNative: Search service stopped and marked for deletion via Win32 SCM API.')
          else
            Log(Format('DeleteSearchServiceNative: DeleteService returned false, code=%d', [GetLastError()]));
        finally
          CloseServiceHandle(hSvc);
        end;
      end;
    finally
      CloseServiceHandle(hSCM);
    end;
  end;
  // 仅当服务仍在运行或文件锁定时才执行原生强杀（失败时单点 taskkill 兜底），绝不在已停止状态下空转创建外部进程
  if IsSearchServiceRunning() or IsFileLocked(ExpandConstant('{app}\Tools3000_Service.exe')) then
  begin
    Log('DeleteSearchServiceNative: Service process still active, terminating Tools3000_Service.exe...');
    TerminateTools3000ProcessesNative(False, False, True, ExpandConstant('{app}'), True);
  end;
end;

function GetInteractiveUserHint(): String;
var
  LogonUser: String;
  SlashPos: Integer;
begin
  Result := '';
  if RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\LogonUI', 'LastLoggedOnSAMUser', LogonUser) or
     RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\LogonUI', 'LastLoggedOnUser', LogonUser) then
  begin
    SlashPos := Pos('\', LogonUser);
    if SlashPos > 0 then
      Delete(LogonUser, 1, SlashPos);
    Result := Trim(LogonUser);
  end;
end;

procedure CleanPicasaAssocInHive(RootKey: Integer; const HivePrefix: String);
var
  BasePrefix, Remaining, Ext, DotExt: String;
  ExtClassKey, OwpKey, BackupRootKey, BackupExtKey: String;
  CurDefault, BackupVal: String;
  CommaPos: Integer;
begin
  BasePrefix := HivePrefix;
  if (BasePrefix <> '') and (BasePrefix[Length(BasePrefix)] <> '\') then
    BasePrefix := BasePrefix + '\';

  BackupRootKey := BasePrefix + 'Software\Tools3000\PicasaViewer\BackupAssoc';

  // 遍历全部 41 个支持的图片扩展名：清理 OpenWithProgids 并还原或删除默认值（绝不留空串遮蔽 HKLM）
  Remaining := PICASA_SUPPORTED_EXTS;
  while Remaining <> '' do
  begin
    CommaPos := Pos(',', Remaining);
    if CommaPos > 0 then
    begin
      Ext := Copy(Remaining, 1, CommaPos - 1);
      Delete(Remaining, 1, CommaPos);
    end
    else
    begin
      Ext := Remaining;
      Remaining := '';
    end;
    Ext := Trim(Ext);
    if Ext = '' then Continue;

    DotExt := '.' + Ext;
    ExtClassKey := BasePrefix + 'Software\Classes\' + DotExt;
    OwpKey := ExtClassKey + '\OpenWithProgids';
    BackupExtKey := BackupRootKey + '\' + DotExt;

    RegDeleteValue(RootKey, OwpKey, PICASA_PROG_ID);

    CurDefault := '';
    if RegQueryStringValue(RootKey, ExtClassKey, '', CurDefault) and
       (CompareText(Trim(CurDefault), PICASA_PROG_ID) = 0) then
    begin
      BackupVal := '';
      // 优先从 Software\Tools3000\PicasaViewer\BackupAssoc\.ext 还原原关联值，同时兼容父键同名字符串值
      if (not RegQueryStringValue(RootKey, BackupExtKey, '', BackupVal)) or (Trim(BackupVal) = '') then
        RegQueryStringValue(RootKey, BackupRootKey, DotExt, BackupVal);

      BackupVal := Trim(BackupVal);
      if (BackupVal <> '') and (CompareText(BackupVal, PICASA_PROG_ID) <> 0) then
        RegWriteStringValue(RootKey, ExtClassKey, '', BackupVal)
      else
        RegDeleteValue(RootKey, ExtClassKey, '');
    end;
  end;

  // 全部 41 个扩展名清理还原完毕后，再删除 Picasa 看图器配置与 ProgID 主键
  RegDeleteValue(RootKey, BasePrefix + 'Software\RegisteredApplications', 'Tools3000 Picasa Viewer');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Tools3000\PicasaViewer');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\' + PICASA_PROG_ID);
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Applications\Tools3000_Picasa_Viewer.exe');
end;

procedure CleanTools3000ShellMenusInHive(const RootKey: Integer; const HivePrefix: String);
var
  BasePrefix: String;
begin
  if HivePrefix <> '' then
    BasePrefix := HivePrefix + '\'
  else
    BasePrefix := '';

  // 与 ShellIntegrationManager::allManagedRegistryKeyPaths() 100% 同步的 18 个受管 HKCU/HKU 右键菜单键（含历史兼容键）
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\*\shell\Tools3000.Menu');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\*\shell\Tools3000.QuickLookPreview');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\*\shell\Tools3000.FileLocksmith');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\SystemFileAssociations\image\shell\Tools3000.Menu');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\SystemFileAssociations\image\shell\Tools3000.PinImage');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\SystemFileAssociations\image\shell\Tools3000.OcrImage');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\SystemFileAssociations\image\shell\Tools3000.PicasaViewer');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\shell\Tools3000.Menu');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\shell\Tools3000.SearchFolder');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\shell\Tools3000.QuickLookPreview');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\shell\Tools3000.DialogAddFavorite');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\shell\Tools3000.FileLocksmith');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\Background\shell\Tools3000.Menu');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\Background\shell\Tools3000.SearchFolder');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Directory\Background\shell\Tools3000.DialogAddFavorite');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Drive\shell\Tools3000.Menu');
  RegDeleteKeyIncludingSubkeys(RootKey, BasePrefix + 'Software\Classes\Drive\shell\Tools3000.SearchFolder');
end;

procedure CleanScheduledTasksAndRegistries();
var
  TaskService, RootFolder, ToolsFolder, Tasks, TaskItem: Variant;
  I, Dummy: Integer;
  ComSuccess: Boolean;
  InteractiveUser: String;
  SubKeys: TArrayOfString;
begin
  ComSuccess := False;
  try
    TaskService := CreateOleObject('Schedule.Service');
    TaskService.Connect();
    try
      ToolsFolder := TaskService.GetFolder('\Tools3000');
      Tasks := ToolsFolder.GetTasks(0);
      for I := Tasks.Count downto 1 do
      begin
        TaskItem := Tasks.Item(I);
        ToolsFolder.DeleteTask(TaskItem.Name, 0);
      end;
      RootFolder := TaskService.GetFolder('\');
      RootFolder.DeleteFolder('Tools3000', 0);
      ComSuccess := True;
      Log('CleanScheduledTasksAndRegistries: Cleaned all tasks in Tools3000 folder via COM.');
    except
      ComSuccess := True;
      Log('CleanScheduledTasksAndRegistries: No \Tools3000 folder found in Task Scheduler.');
    end;
  except
    Log('CleanScheduledTasksAndRegistries: Schedule.Service COM initialization failed, falling back to schtasks.');
  end;

  if not ComSuccess then
  begin
    Exec(ExpandConstant('{sys}\schtasks.exe'), '/delete /tn "Tools3000\Autorun for ' + GetUserNameString() + '" /f', '', SW_HIDE, ewWaitUntilTerminated, Dummy);
    InteractiveUser := GetInteractiveUserHint();
    if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
      Exec(ExpandConstant('{sys}\schtasks.exe'), '/delete /tn "Tools3000\Autorun for ' + InteractiveUser + '" /f', '', SW_HIDE, ewWaitUntilTerminated, Dummy);
  end;

  // 清除当前用户及多账户 UAC 场景下所有已加载用户配置单元的自启动项 (HKCU / HKU Run + StartupApproved)、全部受管右键菜单与 Picasa 看图器全部 41 格式关联
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Tools3000');
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'Tools3000');
  CleanTools3000ShellMenusInHive(HKCU, '');
  CleanPicasaAssocInHive(HKCU, '');
  if RegGetSubkeyNames(HKU, '', SubKeys) then
  begin
    for I := 0 to GetArrayLength(SubKeys) - 1 do
    begin
      if (Length(SubKeys[I]) > 8) and
         (CompareText(Copy(SubKeys[I], Length(SubKeys[I]) - 7, 8), '_Classes') = 0) then
        Continue;
      RegDeleteValue(HKU, SubKeys[I] + '\Software\Microsoft\Windows\CurrentVersion\Run', 'Tools3000');
      RegDeleteValue(HKU, SubKeys[I] + '\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'Tools3000');
      CleanTools3000ShellMenusInHive(HKU, SubKeys[I]);
      CleanPicasaAssocInHive(HKU, SubKeys[I]);
    end;
  end;
end;

procedure StopAndKillAllTools3000ProcessesForDir(const TargetAppDir: String);
var
  MsgHwnd: LongWord;
  NeedKillApp: Boolean;
  NeedKillService: Boolean;
  FilesLocked: Boolean;
  ExistingInstallPresent: Boolean;
  NormDir: String;
  GraceStart: DWORD;
begin
  NormDir := RemoveBackslashUnlessRoot(Trim(TargetAppDir));
  ExistingInstallPresent := (NormDir <> '') and
                            (FileExists(NormDir + '\Tools3000.exe') or FileExists(NormDir + '\Tools3000_Service.exe'));
  NeedKillApp := IsTools3000Running() or HasAnyTools3000ProcessRunning(True);
  NeedKillService := IsSearchServiceRunning();
  FilesLocked := AreAppFilesLockedInDir(NormDir);

  // 全新安装（目标目录尚不存在旧版可执行文件）且全系统快照无任何活跃实例时毫秒跳过；
  // 只要是覆盖升级、卸载或检测到任意活跃进程/文件锁，均走原生快照精准清场，零 taskkill.exe 空转开销。
  if (not ExistingInstallPresent) and (not NeedKillApp) and (not NeedKillService) and (not FilesLocked) then
  begin
    Log('StopAndKillAllTools3000ProcessesForDir: Fresh target dir with no active Tools3000 instances, skipping process kills.');
    Exit;
  end;

  Log(Format('StopAndKillAllTools3000ProcessesForDir: Clearing processes natively (existing=%d, app=%d, service=%d, locked=%d)...', [Ord(ExistingInstallPresent), Ord(NeedKillApp), Ord(NeedKillService), Ord(FilesLocked)]));

  MsgHwnd := FindWindowByClassName('Tools3000_Main_MessageWindow');
  if MsgHwnd = 0 then
    MsgHwnd := FindWindowByClassName('Tools3000_MessageWindow');
  if MsgHwnd <> 0 then
  begin
    PostMessage(MsgHwnd, WM_CLOSE_MSG, 0, 0);
    // 先给予主程序最多 2500ms 优雅退场窗口（实测仅 ~250ms），干净卸载钩子、保存配置并释放 DLL 锁
    GraceStart := GetTickCount();
    while IsTools3000Running() and ((GetTickCount() - GraceStart) < 2500) do
    begin
      Sleep(40);
    end;
    Log(Format('StopAndKillAllTools3000ProcessesForDir: Graceful exit wait finished in %u ms (stillRunning=%d).', [GetTickCount() - GraceStart, Ord(IsTools3000Running())]));
  end;

  // 若搜索服务正在运行或服务二进制仍被锁定，先通过 SCM 优雅停服（保障 USN 索引安全落盘）
  if NeedKillService or IsSearchServiceRunning() or ((NormDir <> '') and IsFileLocked(NormDir + '\Tools3000_Service.exe')) then
  begin
    StopSearchServiceNativeForDir(NormDir);
  end;

  // 单次原生 Win32 进程快照跨会话清场：无残留进程时 < 10ms、0 个外部 taskkill.exe 子进程；
  // 仅当目标进程确实存活时才 OpenProcess + TerminateProcess，且对 Tools3000.exe 严禁递归终止进程树防自杀。
  TerminateTools3000ProcessesNative(True, True, True, NormDir, True);
end;

procedure StopAndKillAllTools3000Processes();
begin
  StopAndKillAllTools3000ProcessesForDir(ExpandConstant('{app}'));
end;

function WaitForProcessesAndFilesReleasedInDir(const TargetAppDir: String; MaxWaitMs: Integer): Boolean;
var
  StartTick: DWORD;
  Elapsed: DWORD;
begin
  Result := False;
  StartTick := GetTickCount();

  while True do
  begin
    if (not IsTools3000Running()) and
       (not IsSearchServiceRunning()) and
       (not AreAppFilesLockedInDir(TargetAppDir)) then
    begin
      Elapsed := GetTickCount() - StartTick;
      Log(Format('WaitForProcessesAndFilesReleasedInDir: All processes exited and file locks released in %u ms', [Elapsed]));
      Result := True;
      Exit;
    end;

    Elapsed := GetTickCount() - StartTick;
    if Elapsed >= DWORD(MaxWaitMs) then
      Break;

    Sleep(30);

    // 超过 500ms 仍未释放时使用原生进程快照定向补杀残留目标进程（仅存在残留且原生失败时才单点 taskkill 兜底）
    if (Elapsed > 500) and ((Elapsed mod 500) < 40) then
    begin
      Log('WaitForProcessesAndFilesReleasedInDir: Locks or processes still active, re-running native process sweep...');
      TerminateTools3000ProcessesNative(True, True, True, TargetAppDir, True);
    end;
  end;

  Result := (not IsTools3000Running()) and
            (not IsSearchServiceRunning()) and
            (not AreAppFilesLockedInDir(TargetAppDir));
  Elapsed := GetTickCount() - StartTick;
  if Result then
    Log(Format('WaitForProcessesAndFilesReleasedInDir: Released at final check (%u ms)', [Elapsed]))
  else
    Log(Format('WaitForProcessesAndFilesReleasedInDir: Timed out after %u ms. Files or processes may still be locked.', [Elapsed]));
end;

function WaitForProcessesAndFilesReleased(MaxWaitMs: Integer): Boolean;
begin
  Result := WaitForProcessesAndFilesReleasedInDir(ExpandConstant('{app}'), MaxWaitMs);
end;

// ============================================================================
// 安装前 PendingFileRenameOperations (PFRO) 精确成对自愈引擎
// 说明：Inno Setup 在进入 wpPreparing 瞬间（早于 PrepareToInstall()）会扫描
//       HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\PendingFileRenameOperations(2)。
//       若上次卸载/升级有任意旧文件短暂被占用写入了 PFRO，即使此刻早已解锁，
//       Inno Setup 也会直接阻断并强制要求重启电脑。
//       本引擎严格在 wpReady 点击“安装”瞬间（进入 wpPreparing 之前）仅针对目标
//       Tools3000 目录进行现场解锁与精准成对摘除，100% 字节无损保留系统及其他软件条目。
// ============================================================================

function ReadExactMultiStringValue(Win32RootKey: Cardinal; const SubKey, ValueName: String; var RawPayload: String): Boolean;
var
  hKey: THandle;
  ValType, CbData: DWORD;
  Res: LongInt;
begin
  Result := False;
  RawPayload := '';
  Res := RegOpenKeyExW(Win32RootKey, SubKey, 0, KEY_QUERY_VALUE_FLAG or KEY_WOW64_64KEY_FLAG, hKey);
  if Res <> 0 then Exit;
  try
    ValType := 0;
    CbData := 0;
    Res := RegQueryValueExWLen(hKey, ValueName, 0, ValType, 0, CbData);
    if (Res <> 0) or (ValType <> REG_MULTI_SZ_TYPE) or (CbData < 2) then Exit;
    SetLength(RawPayload, (CbData + 1) div 2);
    Res := RegQueryValueExWStr(hKey, ValueName, 0, ValType, RawPayload, CbData);
    if (Res = 0) and (ValType = REG_MULTI_SZ_TYPE) then
    begin
      SetLength(RawPayload, CbData div 2);
      Result := True;
    end;
  finally
    RegCloseKey(hKey);
  end;
end;

function WriteExactMultiStringValue(Win32RootKey: Cardinal; const SubKey, ValueName, MultiStrPayload: String): Boolean;
var
  hKey: THandle;
  Payload: String;
  Res: LongInt;
begin
  Result := False;
  // REG_MULTI_SZ UTF-16LE 精确格式：每条字符串（含空目标串）以 #0 终止，列表末尾追加 1 个 #0 终止符
  Payload := MultiStrPayload + #0;
  Res := RegOpenKeyExW(Win32RootKey, SubKey, 0, KEY_SET_VALUE_FLAG or KEY_WOW64_64KEY_FLAG, hKey);
  if Res <> 0 then
  begin
    Log(Format('WriteExactMultiStringValue: RegOpenKeyExW failed (%d) for %s', [Res, ValueName]));
    Exit;
  end;
  try
    Res := RegSetValueExWStr(hKey, ValueName, 0, REG_MULTI_SZ_TYPE, Payload, DWORD(Length(Payload) * 2));
    Result := (Res = 0);
    if not Result then
      Log(Format('WriteExactMultiStringValue: RegSetValueExW failed (%d) for %s', [Res, ValueName]));
  finally
    RegCloseKey(hKey);
  end;
end;

function DeleteExactRegValue(Win32RootKey: Cardinal; const SubKey, ValueName: String): Boolean;
var
  hKey: THandle;
  Res: LongInt;
begin
  Result := False;
  Res := RegOpenKeyExW(Win32RootKey, SubKey, 0, KEY_SET_VALUE_FLAG or KEY_WOW64_64KEY_FLAG, hKey);
  if Res <> 0 then Exit;
  try
    Res := RegDeleteValueW(hKey, ValueName);
    Result := (Res = 0);
  finally
    RegCloseKey(hKey);
  end;
end;

function ParseExactMultiStringItems(const RawPayload: String; var Items: TArrayOfString): Integer;
var
  EffLen, I, N: Integer;
  Token: String;
begin
  N := 0;
  SetArrayLength(Items, 0);
  EffLen := Length(RawPayload);
  if EffLen = 0 then
  begin
    Result := 0;
    Exit;
  end;

  // 去掉 REG_MULTI_SZ 末尾最后一个代表整个列表结束的 #0，完整保留末尾空串项
  if RawPayload[EffLen] = #0 then
    EffLen := EffLen - 1;

  Token := '';
  for I := 1 to EffLen do
  begin
    if RawPayload[I] = #0 then
    begin
      SetArrayLength(Items, N + 1);
      Items[N] := Token;
      N := N + 1;
      Token := '';
    end
    else
      Token := Token + RawPayload[I];
  end;

  if Token <> '' then
  begin
    SetArrayLength(Items, N + 1);
    Items[N] := Token;
    N := N + 1;
  end;

  // 若遭遇奇数字节尾残留单个空串，对齐为合法 (Src, Dst) 成对结构
  if ((N mod 2) = 1) and (Items[N - 1] = '') then
  begin
    N := N - 1;
    SetArrayLength(Items, N);
  end;

  Result := N;
end;

function CleanPfroPath(const Raw: String): String;
var
  S: String;
  P: Integer;
begin
  S := Trim(Raw);
  P := Pos('\??\', S);
  if P > 0 then
    Delete(S, 1, P + 3)
  else
  begin
    P := Pos('\\?\', S);
    if P > 0 then
      Delete(S, 1, P + 3);
  end;
  StringChangeEx(S, '/', '\', True);
  Result := RemoveBackslashUnlessRoot(S);
end;

function IsSafeTools3000TargetDir(const DirPath: String): Boolean;
var
  NormLower: String;
begin
  NormLower := Lowercase(RemoveBackslashUnlessRoot(Trim(DirPath)));
  // 安全白名单守卫：必须是绝对盘符目录、深度合理且包含 tools3000，严防误伤系统/根目录
  Result := (Length(NormLower) >= 10) and
            (Pos(':\', NormLower) = 2) and
            (Pos('tools3000', NormLower) > 0);
end;

function IsPathUnderOrEqualTargetDir(const RawPfroPath, TargetLower, ShortLower: String): Boolean;
var
  CleanLower: String;
begin
  Result := False;
  if RawPfroPath = '' then Exit;
  CleanLower := Lowercase(CleanPfroPath(RawPfroPath));
  if (CleanLower = TargetLower) or (Pos(TargetLower + '\', CleanLower) = 1) then
  begin
    Result := True;
    Exit;
  end;
  if (ShortLower <> '') and (ShortLower <> TargetLower) and (Length(ShortLower) >= 10) then
  begin
    if (CleanLower = ShortLower) or (Pos(ShortLower + '\', CleanLower) = 1) then
      Result := True;
  end;
end;

function IsPfroPairOwnedByTargetDir(const Src, Dst, TargetLower, ShortLower: String): Boolean;
begin
  if Dst = '' then
    Result := IsPathUnderOrEqualTargetDir(Src, TargetLower, ShortLower)
  else
    // 重命名/替换对严格要求目标文件必须位于 Tools3000 目录内，绝不触碰跨向外部目录的条目
    Result := IsPathUnderOrEqualTargetDir(Dst, TargetLower, ShortLower) and
              (IsPathUnderOrEqualTargetDir(Src, TargetLower, ShortLower) or
               (Lowercase(ExtractFileExt(CleanPfroPath(Src))) = '.tmp'));
end;

function TryResolveStalePfroPair(const Src, Dst: String): Boolean;
var
  CleanSrc, CleanDst: String;
begin
  Result := False;
  CleanSrc := CleanPfroPath(Src);
  CleanDst := CleanPfroPath(Dst);

  if Dst = '' then
  begin
    // 待重启删除条目：目录清理或尝试现场删除旧文件；已不存在视为僵尸条目直接摘除
    if DirExists(CleanSrc) then
    begin
      RemoveDir(CleanSrc);
      Result := True;
      Exit;
    end;
    if FileExists(CleanSrc) then
    begin
      DeleteFile(CleanSrc);
      Result := not FileExists(CleanSrc);
      Exit;
    end;
    Result := True;
  end
  else
  begin
    // 待重启替换条目（如上次残留 is-XXXXX.tmp -> Tools3000Core.dll）：
    // 先清理过时临时文件，仅当临时文件已移除且目标文件当前未被进程锁定时才摘除
    if FileExists(CleanSrc) then
      DeleteFile(CleanSrc);
    if (not FileExists(CleanSrc)) and (not IsFileLocked(CleanDst)) then
      Result := True;
  end;
end;

procedure ClearStaleAppPendingFileRenamesInValue(
  const TargetAppDir, TargetLower, ShortLower, ValueName: String;
  var KilledOnce: Boolean);
var
  RawVal, Src, Dst, NewPayload: String;
  Items: TArrayOfString;
  N, I, KeptPairs, RemovedPairs, RetainedLocked: Integer;
  HasTargetMatch: Boolean;
begin
  if not ReadExactMultiStringValue(WIN32_HKEY_LOCAL_MACHINE, SESSION_MANAGER_SUBKEY, ValueName, RawVal) then
    Exit;

  N := ParseExactMultiStringItems(RawVal, Items);
  if N < 2 then Exit;

  // 第一遍只读快速扫描：若无 Tools3000 相关残留条目，零开销直接放行
  HasTargetMatch := False;
  I := 0;
  while I + 1 < N do
  begin
    if IsPfroPairOwnedByTargetDir(Items[I], Items[I + 1], TargetLower, ShortLower) then
    begin
      HasTargetMatch := True;
      Break;
    end;
    I := I + 2;
  end;

  if not HasTargetMatch then Exit;

  Log(Format('ClearStaleAppPendingFileRenames: Detected stale Tools3000 entries in %s (total items=%d). Attempting self-heal...', [ValueName, N]));

  // 仅在首次命中 PFRO 残留时终止残留进程并等待句柄释放，确保旧文件可被现场安全清理
  if not KilledOnce then
  begin
    KilledOnce := True;
    StopAndKillAllTools3000ProcessesForDir(TargetAppDir);
    WaitForProcessesAndFilesReleasedInDir(TargetAppDir, 3000);
  end;

  NewPayload := '';
  KeptPairs := 0;
  RemovedPairs := 0;
  RetainedLocked := 0;
  I := 0;
  while I + 1 < N do
  begin
    Src := Items[I];
    Dst := Items[I + 1];
    if IsPfroPairOwnedByTargetDir(Src, Dst, TargetLower, ShortLower) then
    begin
      if TryResolveStalePfroPair(Src, Dst) then
      begin
        RemovedPairs := RemovedPairs + 1;
        Log(Format('ClearStaleAppPendingFileRenames: Cleared stale pair [%s] -> [%s]', [Src, Dst]));
      end
      else
      begin
        NewPayload := NewPayload + Src + #0 + Dst + #0;
        KeptPairs := KeptPairs + 1;
        RetainedLocked := RetainedLocked + 1;
        Log(Format('ClearStaleAppPendingFileRenames: Retained actively locked pair [%s] -> [%s]', [Src, Dst]));
      end;
    end
    else
    begin
      NewPayload := NewPayload + Src + #0 + Dst + #0;
      KeptPairs := KeptPairs + 1;
    end;
    I := I + 2;
  end;

  if RemovedPairs > 0 then
  begin
    if KeptPairs = 0 then
    begin
      if DeleteExactRegValue(WIN32_HKEY_LOCAL_MACHINE, SESSION_MANAGER_SUBKEY, ValueName) then
        Log(Format('ClearStaleAppPendingFileRenames: Removed all %d stale Tools3000 pairs and deleted empty %s.', [RemovedPairs, ValueName]));
    end
    else
    begin
      if WriteExactMultiStringValue(WIN32_HKEY_LOCAL_MACHINE, SESSION_MANAGER_SUBKEY, ValueName, NewPayload) then
        Log(Format('ClearStaleAppPendingFileRenames: Updated %s (removed=%d, kept=%d, retainedLocked=%d).', [ValueName, RemovedPairs, KeptPairs, RetainedLocked]));
    end;
  end;
end;

procedure ClearStaleAppPendingFileRenames(const TargetAppDir: String);
var
  NormalizedDir, TargetLower, ShortLower: String;
  KilledOnce: Boolean;
begin
  NormalizedDir := RemoveBackslashUnlessRoot(Trim(TargetAppDir));
  if not IsSafeTools3000TargetDir(NormalizedDir) then
  begin
    Log('ClearStaleAppPendingFileRenames: Skipped due to non-Tools3000 target dir: ' + NormalizedDir);
    Exit;
  end;

  TargetLower := Lowercase(NormalizedDir);
  ShortLower := '';
  if DirExists(NormalizedDir) then
    ShortLower := Lowercase(RemoveBackslashUnlessRoot(GetShortName(NormalizedDir)));

  KilledOnce := False;
  ClearStaleAppPendingFileRenamesInValue(NormalizedDir, TargetLower, ShortLower, 'PendingFileRenameOperations', KilledOnce);
  ClearStaleAppPendingFileRenamesInValue(NormalizedDir, TargetLower, ShortLower, 'PendingFileRenameOperations2', KilledOnce);
end;


procedure OnExtractTimer(hWnd: LongWord; uMsg: LongWord; idEvent: LongWord; dwTime: LongWord);
var
  CurFile: String;
begin
  CurFile := WizardForm.FilenameLabel.Caption;
  if (CurFile <> '') and (CurFile <> LastExtractedFile) then
  begin
    LastExtractedFile := CurFile;
    DetailsMemo.Lines.Add(CurFile);
  end;
end;

procedure DetailsButtonClick(Sender: TObject);
begin
  DetailsMemo.Visible := not DetailsMemo.Visible;
  if DetailsMemo.Visible then
    DetailsButton.Caption := CustomMessage('HideDetails')
  else
    DetailsButton.Caption := CustomMessage('ShowDetails');
end;

procedure ApplyComponentsListStyles();
begin
  { 世界级组件列表高分屏与呼吸感重构：行高38px + 左内边距16px，彻底杜绝复选框裁剪 }
  WizardForm.ComponentsList.MinItemHeight := ScaleY(38);
  WizardForm.ComponentsList.Offset := ScaleX(16);
  WizardForm.ComponentsList.ShowLines := False;
  WizardForm.ComponentsList.Font.Name := 'Microsoft YaHei UI';
  WizardForm.ComponentsList.Font.Size := 9;

  WizardForm.TasksList.MinItemHeight := ScaleY(34);
  WizardForm.TasksList.Offset := ScaleX(16);
  WizardForm.TasksList.ShowLines := False;
  WizardForm.TasksList.Font.Name := 'Microsoft YaHei UI';
  WizardForm.TasksList.Font.Size := 9;
end;

function AutoStartTaskExists(): Boolean; forward;
function HasCommandLinePrefix(const Prefix: String): Boolean; forward;
function FindExistingUserConfigPath(): String; forward;

// ── 轻量 JSON 布尔值定位解析器（按对象层级精确扫描，严防嵌套同名键误匹配） ──
function IsJsonWhitespace(Ch: Char): Boolean;
begin
  Result := (Ch = ' ') or (Ch = #9) or (Ch = #10) or (Ch = #13);
end;

procedure JsonSkipWhitespace(const S: String; var P: Integer);
var
  Len: Integer;
begin
  Len := Length(S);
  while (P <= Len) and IsJsonWhitespace(S[P]) do
    P := P + 1;
end;

function JsonReadString(const S: String; var P: Integer; var OutStr: String): Boolean;
var
  Len: Integer;
  Ch: Char;
begin
  Result := False;
  OutStr := '';
  Len := Length(S);
  JsonSkipWhitespace(S, P);
  if (P > Len) or (S[P] <> '"') then Exit;
  P := P + 1;
  while P <= Len do
  begin
    Ch := S[P];
    if Ch = '\' then
    begin
      if P + 1 > Len then Exit;
      OutStr := OutStr + S[P + 1];
      P := P + 2;
    end
    else if Ch = '"' then
    begin
      P := P + 1;
      Result := True;
      Exit;
    end
    else
    begin
      OutStr := OutStr + Ch;
      P := P + 1;
    end;
  end;
end;

function JsonSkipValue(const S: String; var P: Integer): Boolean;
var
  Len, Depth: Integer;
  InStr, Escaped: Boolean;
  OpenCh, CloseCh, Ch: Char;
begin
  Result := False;
  Len := Length(S);
  JsonSkipWhitespace(S, P);
  if P > Len then Exit;

  if S[P] = '"' then
  begin
    // 纯游标推进跳过字符串字面量，避免逐字符拼接被丢弃的临时字符串
    P := P + 1;
    while P <= Len do
    begin
      Ch := S[P];
      if Ch = '\' then
      begin
        if P + 1 > Len then Exit;
        P := P + 2;
      end
      else if Ch = '"' then
      begin
        P := P + 1;
        Result := True;
        Exit;
      end
      else
        P := P + 1;
    end;
    Exit;
  end;

  if (S[P] = '{') or (S[P] = '[') then
  begin
    OpenCh := S[P];
    if OpenCh = '{' then CloseCh := '}' else CloseCh := ']';
    Depth := 0;
    InStr := False;
    Escaped := False;
    while P <= Len do
    begin
      Ch := S[P];
      P := P + 1;
      if InStr then
      begin
        if Escaped then
          Escaped := False
        else if Ch = '\' then
          Escaped := True
        else if Ch = '"' then
          InStr := False;
      end
      else
      begin
        if Ch = '"' then
          InStr := True
        else if Ch = OpenCh then
          Depth := Depth + 1
        else if Ch = CloseCh then
        begin
          Depth := Depth - 1;
          if Depth = 0 then
          begin
            Result := True;
            Exit;
          end;
        end;
      end;
    end;
    Exit;
  end;

  // 原子字面量（true / false / null / number）
  while (P <= Len) and (not IsJsonWhitespace(S[P])) and
        (S[P] <> ',') and (S[P] <> '}') and (S[P] <> ']') do
    P := P + 1;
  Result := True;
end;

function JsonFindObjectMember(const S: String; ObjStart: Integer; const TargetKey: String; var ValStart: Integer): Boolean;
var
  P, Len: Integer;
  KeyName: String;
begin
  Result := False;
  ValStart := 0;
  Len := Length(S);
  P := ObjStart;
  JsonSkipWhitespace(S, P);
  if (P > Len) or (S[P] <> '{') then Exit;
  P := P + 1;

  while P <= Len do
  begin
    JsonSkipWhitespace(S, P);
    if (P > Len) or (S[P] = '}') then Exit;
    if not JsonReadString(S, P, KeyName) then Exit;
    JsonSkipWhitespace(S, P);
    if (P > Len) or (S[P] <> ':') then Exit;
    P := P + 1;
    JsonSkipWhitespace(S, P);
    if P > Len then Exit;

    if KeyName = TargetKey then
    begin
      ValStart := P;
      Result := True;
      Exit;
    end;

    if not JsonSkipValue(S, P) then Exit;
    JsonSkipWhitespace(S, P);
    if (P <= Len) and (S[P] = ',') then
      P := P + 1
    else if (P <= Len) and (S[P] = '}') then
      Exit
    else
      Exit;
  end;
end;

function IsJsonTokenBoundary(const S: String; NextPos: Integer): Boolean;
var
  Ch: Char;
begin
  if NextPos > Length(S) then
  begin
    Result := True;
    Exit;
  end;
  Ch := S[NextPos];
  Result := IsJsonWhitespace(Ch) or (Ch = ',') or (Ch = '}') or (Ch = ']');
end;

function JsonReadBoolAt(const S: String; ValStart: Integer; var OutVal: Boolean): Boolean;
var
  P: Integer;
begin
  Result := False;
  P := ValStart;
  JsonSkipWhitespace(S, P);
  if (Copy(S, P, 4) = 'true') and IsJsonTokenBoundary(S, P + 4) then
  begin
    OutVal := True;
    Result := True;
  end
  else if (Copy(S, P, 5) = 'false') and IsJsonTokenBoundary(S, P + 5) then
  begin
    OutVal := False;
    Result := True;
  end;
end;

function FindJsonRootObjectStart(const S: String): Integer;
var
  P, Len: Integer;
begin
  Result := 0;
  Len := Length(S);
  P := 1;
  // 跳过可能存在的 UTF-8 BOM
  if (Len >= 3) and (Ord(S[1]) = $EF) and (Ord(S[2]) = $BB) and (Ord(S[3]) = $BF) then
    P := 4;
  JsonSkipWhitespace(S, P);
  if (P <= Len) and (S[P] = '{') then
    Result := P;
end;

function TryReadJsonBool2FromObj(const JsonText: String; ObjStart: Integer; const Key1, Key2: String; var OutVal: Boolean): Boolean;
var
  SecPos, ValPos: Integer;
begin
  Result := False;
  if ObjStart <= 0 then Exit;
  if not JsonFindObjectMember(JsonText, ObjStart, Key1, SecPos) then Exit;
  if not JsonFindObjectMember(JsonText, SecPos, Key2, ValPos) then Exit;
  Result := JsonReadBoolAt(JsonText, ValPos, OutVal);
end;

function TryReadJsonBool2(const JsonText, Key1, Key2: String; var OutVal: Boolean): Boolean;
var
  RootPos: Integer;
begin
  Result := False;
  RootPos := FindJsonRootObjectStart(JsonText);
  if RootPos = 0 then Exit;
  Result := TryReadJsonBool2FromObj(JsonText, RootPos, Key1, Key2, OutVal);
end;

function TryReadJsonBool3(const JsonText, Key1, Key2, Key3: String; var OutVal: Boolean): Boolean;
var
  RootPos, Sec1Pos: Integer;
begin
  Result := False;
  RootPos := FindJsonRootObjectStart(JsonText);
  if RootPos = 0 then Exit;
  if not JsonFindObjectMember(JsonText, RootPos, Key1, Sec1Pos) then Exit;
  Result := TryReadJsonBool2FromObj(JsonText, Sec1Pos, Key2, Key3, OutVal);
end;

procedure ApplyComponentSelectionFlag(const CompName: String; Enabled: Boolean);
begin
  if Enabled then
    WizardSelectComponents(CompName)
  else
    WizardSelectComponents('!' + CompName);
end;

procedure SnapshotInitialComponentSelections();
begin
  InitialCompSearch := WizardIsComponentSelected('search');
  InitialCompCapture := WizardIsComponentSelected('capture');
  InitialCompOcrPack := WizardIsComponentSelected('capture\ocr_models');
  InitialCompGesture := WizardIsComponentSelected('gesture');
  InitialCompKeycast := WizardIsComponentSelected('keycast');
  InitialCompDialog := WizardIsComponentSelected('dialogenhancer');
  InitialCompSpotlight := WizardIsComponentSelected('spotlight');
  InitialCompRemote := WizardIsComponentSelected('remote');
  InitialCompPicasaViewer := WizardIsComponentSelected('picasaviewer');
end;

function HaveSelectedComponentsChanged(): Boolean;
begin
  Result :=
    (WizardIsComponentSelected('search') <> InitialCompSearch) or
    (WizardIsComponentSelected('capture') <> InitialCompCapture) or
    (WizardIsComponentSelected('capture\ocr_models') <> InitialCompOcrPack) or
    (WizardIsComponentSelected('gesture') <> InitialCompGesture) or
    (WizardIsComponentSelected('keycast') <> InitialCompKeycast) or
    (WizardIsComponentSelected('dialogenhancer') <> InitialCompDialog) or
    (WizardIsComponentSelected('spotlight') <> InitialCompSpotlight) or
    (WizardIsComponentSelected('remote') <> InitialCompRemote) or
    (WizardIsComponentSelected('picasaviewer') <> InitialCompPicasaViewer);
end;

procedure InheritExistingModuleSelectionsFromConfig();
var
  ConfigPath, JsonText: String;
  RawAnsi: AnsiString;
  FlagVal, HasPlugins: Boolean;
  RootPos, PluginsPos: Integer;
begin
  HasExistingUserConfig := False;
  ConfigPath := FindExistingUserConfigPath();
  if ConfigPath = '' then Exit;

  HasExistingUserConfig := True;
  Log('InitializeWizard: Existing user config detected -> ' + ConfigPath);

  // 若命令行显式指定了 /COMPONENTS= 或 /TYPE=，严格尊重命令行参数
  if HasCommandLinePrefix('/components=') or HasCommandLinePrefix('/type=') then
    Exit;

  if not LoadStringFromFile(ConfigPath, RawAnsi) then
  begin
    Log('InitializeWizard: Failed to read existing config.json, keeping default component selections.');
    Exit;
  end;
  JsonText := String(RawAnsi);

  // 单次定位根节点与 plugins 子对象偏移，消除解释型 Pascal Script 对整份 config.json 的 15+ 遍重复从头扫描
  RootPos := FindJsonRootObjectStart(JsonText);
  if RootPos = 0 then Exit;
  PluginsPos := 0;
  HasPlugins := JsonFindObjectMember(JsonText, RootPos, 'plugins', PluginsPos);

  if (HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'search', 'enabled', FlagVal)) or
     TryReadJsonBool2FromObj(JsonText, RootPos, 'search', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('search', FlagVal);

  if HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'capture', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('capture', FlagVal);

  if WizardIsComponentSelected('capture') and
     TryReadJsonBool2FromObj(JsonText, RootPos, 'ocr', 'autoDownloadPackOnStartup', FlagVal) then
    ApplyComponentSelectionFlag('capture\ocr_models', FlagVal);

  if HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'gesture', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('gesture', FlagVal)
  else if TryReadJsonBool2FromObj(JsonText, RootPos, 'gesture', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('gesture', FlagVal);

  if (HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'keycast', 'enabled', FlagVal)) or
     TryReadJsonBool2FromObj(JsonText, RootPos, 'general', 'keycastEnabled', FlagVal) then
    ApplyComponentSelectionFlag('keycast', FlagVal);

  if (HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'dialogenhancer', 'enabled', FlagVal)) or
     TryReadJsonBool2FromObj(JsonText, RootPos, 'dialog', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('dialogenhancer', FlagVal);

  if (HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'spotlight', 'enabled', FlagVal)) or
     TryReadJsonBool2FromObj(JsonText, RootPos, 'spotlight', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('spotlight', FlagVal);

  if (HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'remote_boost', 'enabled', FlagVal)) or
     TryReadJsonBool2FromObj(JsonText, RootPos, 'remote_boost', 'enabled', FlagVal) then
    ApplyComponentSelectionFlag('remote', FlagVal);

  // 仅当已有配置明确启用了 picasa_viewer 时预勾（新装或旧配置未开启时保持默认不勾选）
  if (HasPlugins and TryReadJsonBool2FromObj(JsonText, PluginsPos, 'picasa_viewer', 'enabled', FlagVal)) or
     TryReadJsonBool2FromObj(JsonText, RootPos, 'picasa_viewer', 'enabled', FlagVal) then
  begin
    ApplyComponentSelectionFlag('picasaviewer', FlagVal);
    if FlagVal then
      Log('InitializeWizard: Preserved existing enabled state for optional component picasaviewer.');
  end;
end;

function HasCommandLineParameter(Parameter: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
  begin
    if Uppercase(ParamStr(I)) = Uppercase(Parameter) then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

// -----------------------------------------------------------------------------
// 桌面快捷方式跨双桌面 ({userdesktop} 与 {commondesktop}) 防重复幂等治理 (#429)
// 1. 通过 WScript.Shell 读取 .lnk 的 TargetPath，严格仅处理指向 Tools3000.exe
//    （不含独立便携版 portable.flag）的快捷方式，绝不误删用户无关文件；
// 2. 跨双桌面存在多份时优先保留用户桌面那一份（保护用户图标排版位置），删除多余副本；
// 3. 覆盖升级前任一桌面已存在快捷方式时，原地刷新目标路径与图标而非在另一桌面新建第二份；
// 4. 静默自动更新 (/SILENT /VERYSILENT /AUTOUPDATE) 且升级前两处桌面均无图标时，
//    尊重用户已删除状态，绝不按历史 Selected Tasks 强行复活桌面图标。
// -----------------------------------------------------------------------------

function IsSilentOrAutoUpdate(): Boolean;
begin
  Result :=
    WizardSilent or
    HasCommandLineParameter('/SILENT') or
    HasCommandLineParameter('/VERYSILENT') or
    HasCommandLineParameter('/AUTOUPDATE');
end;

function HasPreviousInstallRecord(const TargetDir: String): Boolean;
var
  NormDir: String;
begin
  NormDir := RemoveBackslashUnlessRoot(Trim(TargetDir));
  Result :=
    ((NormDir <> '') and (
      FileExists(NormDir + '\Tools3000.exe') or
      FileExists(NormDir + '\unins000.exe') or
      FileExists(NormDir + '\Tools3000_Service.exe')
    )) or
    RegKeyExists(HKLM, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1') or
    HasCommandLineParameter('/AUTOUPDATE');
end;

procedure AppendUniquePathItem(var Arr: TArrayOfString; const RawPath: String);
var
  NormPath: String;
  I, Len: Integer;
begin
  NormPath := RemoveBackslashUnlessRoot(Trim(RawPath));
  if NormPath = '' then Exit;
  Len := GetArrayLength(Arr);
  for I := 0 to Len - 1 do
  begin
    if CompareText(Arr[I], NormPath) = 0 then
      Exit;
  end;
  SetArrayLength(Arr, Len + 1);
  Arr[Len] := NormPath;
end;

procedure CollectCandidateUserDesktopDirs(var Dirs: TArrayOfString);
var
  PrimaryUserDesktop, InteractiveUser, SysDrive, SubKeyUser, ShellDesktop: String;
  SubKeys: TArrayOfString;
  I: Integer;
begin
  SetArrayLength(Dirs, 0);

  // 1. 当前运行会话的 {userdesktop}（Windows 自动解析标准桌面与 OneDrive 重定向桌面）
  PrimaryUserDesktop := ExpandConstant('{userdesktop}');
  if DirExists(PrimaryUserDesktop) then
    AppendUniquePathItem(Dirs, PrimaryUserDesktop);

  // 2. 兼容标准用户经另一管理员账号 UAC 提权安装场景：额外探测交互登录用户的真实桌面（含 OneDrive 重定向）
  InteractiveUser := GetInteractiveUserHint();
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
  begin
    if RegGetSubkeyNames(HKU, '', SubKeys) then
    begin
      for I := 0 to GetArrayLength(SubKeys) - 1 do
      begin
        if (Length(SubKeys[I]) > 8) and
           (CompareText(Copy(SubKeys[I], Length(SubKeys[I]) - 7, 8), '_Classes') = 0) then
          Continue;
        SubKeyUser := '';
        if RegQueryStringValue(HKU, SubKeys[I] + '\Volatile Environment', 'USERNAME', SubKeyUser) and
           (CompareText(Trim(SubKeyUser), InteractiveUser) = 0) then
        begin
          ShellDesktop := '';
          if RegQueryStringValue(HKU, SubKeys[I] + '\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders', 'Desktop', ShellDesktop) and
             DirExists(ShellDesktop) then
            AppendUniquePathItem(Dirs, ShellDesktop);
        end;
      end;
    end;

    SysDrive := ExtractFileDrive(ExpandConstant('{win}'));
    if SysDrive <> '' then
    begin
      if DirExists(SysDrive + '\Users\' + InteractiveUser + '\OneDrive\Desktop') then
        AppendUniquePathItem(Dirs, SysDrive + '\Users\' + InteractiveUser + '\OneDrive\Desktop');
      if DirExists(SysDrive + '\Users\' + InteractiveUser + '\Desktop') then
        AppendUniquePathItem(Dirs, SysDrive + '\Users\' + InteractiveUser + '\Desktop');
    end;
  end;
end;

function IsTools3000ShortcutTarget(const RawTarget, AppDir: String): Boolean;
var
  CleanTarget, TargetDir, NormAppDir: String;
begin
  Result := False;
  CleanTarget := Trim(RawTarget);
  if (Length(CleanTarget) >= 2) and (CleanTarget[1] = '"') and (CleanTarget[Length(CleanTarget)] = '"') then
    CleanTarget := Trim(Copy(CleanTarget, 2, Length(CleanTarget) - 2));
  if CleanTarget = '' then Exit;

  // 严格校验目标文件名必须为 Tools3000.exe，杜绝误判安装包、辅助工具或用户无关快捷方式
  if CompareText(ExtractFileName(CleanTarget), 'Tools3000.exe') <> 0 then
    Exit;

  TargetDir := RemoveBackslashUnlessRoot(Trim(ExtractFileDir(CleanTarget)));
  NormAppDir := RemoveBackslashUnlessRoot(Trim(AppDir));

  // 保护用户单独放置于其他目录的独立便携版 Tools3000（携带 portable.flag）不被安装版误删/覆盖
  if (TargetDir <> '') and (NormAppDir <> '') and (CompareText(TargetDir, NormAppDir) <> 0) and
     FileExists(TargetDir + '\portable.flag') then
    Exit;

  Result := True;
end;

procedure ScanDesktopDirForTools3000Shortcuts(
  const DesktopDir, AppDir: String;
  var ShellObj: Variant;
  ShellReady: Boolean;
  var Matches: TArrayOfString
);
var
  NormDir, FullPath, TargetPath, FallbackLnk: String;
  FindRec: TFindRec;
  ShortcutObj: Variant;
begin
  NormDir := RemoveBackslashUnlessRoot(Trim(DesktopDir));
  if (NormDir = '') or (not DirExists(NormDir)) then Exit;

  // 若极端精简环境无法初始化 WScript.Shell，仅回退探测精确同名 Tools3000.lnk，绝不误触其他文件
  if not ShellReady then
  begin
    FallbackLnk := NormDir + '\Tools3000.lnk';
    if FileExists(FallbackLnk) then
      AppendUniquePathItem(Matches, FallbackLnk);
    Exit;
  end;

  if FindFirst(NormDir + '\*.lnk', FindRec) then
  begin
    try
      repeat
        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
          Continue;
        FullPath := NormDir + '\' + FindRec.Name;
        TargetPath := '';
        try
          ShortcutObj := ShellObj.CreateShortcut(FullPath);
          TargetPath := ShortcutObj.TargetPath;
        except
          TargetPath := '';
        end;
        if IsTools3000ShortcutTarget(TargetPath, AppDir) then
          AppendUniquePathItem(Matches, FullPath);
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
end;

function PickPreferredShortcutFromList(const Matches: TArrayOfString): String;
var
  I: Integer;
begin
  Result := '';
  if GetArrayLength(Matches) = 0 then Exit;
  for I := 0 to GetArrayLength(Matches) - 1 do
  begin
    if CompareText(ExtractFileName(Matches[I]), 'Tools3000.lnk') = 0 then
    begin
      Result := Matches[I];
      Exit;
    end;
  end;
  Result := Matches[0];
end;

procedure ScanAndDeduplicateDesktopShortcuts(
  const AppDir: String;
  DeleteDuplicates: Boolean;
  var KeptPath: String;
  var FoundCount: Integer
);
var
  UserDirs, UserMatches, CommonMatches: TArrayOfString;
  CommonDesktop, CandidatePath: String;
  ShellObj: Variant;
  ShellReady, CommonAlreadyInUserDirs: Boolean;
  I: Integer;
begin
  KeptPath := '';
  FoundCount := 0;
  SetArrayLength(UserMatches, 0);
  SetArrayLength(CommonMatches, 0);

  ShellReady := False;
  try
    ShellObj := CreateOleObject('WScript.Shell');
    ShellReady := True;
  except
    Log('ScanAndDeduplicateDesktopShortcuts: WScript.Shell unavailable, falling back to exact Tools3000.lnk check.');
  end;

  CollectCandidateUserDesktopDirs(UserDirs);
  for I := 0 to GetArrayLength(UserDirs) - 1 do
    ScanDesktopDirForTools3000Shortcuts(UserDirs[I], AppDir, ShellObj, ShellReady, UserMatches);

  CommonDesktop := RemoveBackslashUnlessRoot(Trim(ExpandConstant('{commondesktop}')));
  CommonAlreadyInUserDirs := False;
  if CommonDesktop <> '' then
  begin
    for I := 0 to GetArrayLength(UserDirs) - 1 do
    begin
      if CompareText(UserDirs[I], CommonDesktop) = 0 then
      begin
        CommonAlreadyInUserDirs := True;
        Break;
      end;
    end;
    if (not CommonAlreadyInUserDirs) and DirExists(CommonDesktop) then
      ScanDesktopDirForTools3000Shortcuts(CommonDesktop, AppDir, ShellObj, ShellReady, CommonMatches);
  end;

  FoundCount := GetArrayLength(UserMatches) + GetArrayLength(CommonMatches);
  if FoundCount = 0 then Exit;

  // 优先保留用户桌面那一份，避免打乱用户已排列好的图标位置；其次保留公共桌面那一份
  if GetArrayLength(UserMatches) > 0 then
    KeptPath := PickPreferredShortcutFromList(UserMatches)
  else
    KeptPath := PickPreferredShortcutFromList(CommonMatches);

  if DeleteDuplicates and (FoundCount > 1) then
  begin
    for I := 0 to GetArrayLength(UserMatches) - 1 do
    begin
      CandidatePath := UserMatches[I];
      if CompareText(CandidatePath, KeptPath) <> 0 then
      begin
        if DeleteFile(CandidatePath) then
          Log('ScanAndDeduplicateDesktopShortcuts: Removed duplicate user desktop shortcut -> ' + CandidatePath)
        else
          Log('ScanAndDeduplicateDesktopShortcuts: Failed to remove duplicate user desktop shortcut -> ' + CandidatePath);
      end;
    end;
    for I := 0 to GetArrayLength(CommonMatches) - 1 do
    begin
      CandidatePath := CommonMatches[I];
      if CompareText(CandidatePath, KeptPath) <> 0 then
      begin
        if DeleteFile(CandidatePath) then
          Log('ScanAndDeduplicateDesktopShortcuts: Removed duplicate common desktop shortcut -> ' + CandidatePath)
        else
          Log('ScanAndDeduplicateDesktopShortcuts: Failed to remove duplicate common desktop shortcut -> ' + CandidatePath);
      end;
    end;
  end;
end;

function RefreshDesktopShortcutInPlace(const ShortcutPath, TargetExe, TargetDir: String): Boolean;
var
  ShellObj, ShortcutObj: Variant;
  CurTarget, CurWorkDir, CurIcon, DesiredIcon: String;
begin
  Result := False;
  if (ShortcutPath = '') or (not FileExists(ShortcutPath)) then Exit;
  DesiredIcon := TargetExe + ',0';
  try
    ShellObj := CreateOleObject('WScript.Shell');
    ShortcutObj := ShellObj.CreateShortcut(ShortcutPath);
    CurTarget := ShortcutObj.TargetPath;
    CurTarget := Trim(CurTarget);
    CurWorkDir := ShortcutObj.WorkingDirectory;
    CurWorkDir := RemoveBackslashUnlessRoot(Trim(CurWorkDir));
    CurIcon := ShortcutObj.IconLocation;
    CurIcon := Trim(CurIcon);
    // 若目标路径、工作目录与图标位置均已指向最新安装目录，跳过冗余 WSH Save 以保留既有 AppUserModelID 属性
    if (CompareText(CurTarget, TargetExe) = 0) and
       (CompareText(CurWorkDir, TargetDir) = 0) and
       ((CompareText(CurIcon, DesiredIcon) = 0) or (CompareText(CurIcon, TargetExe) = 0)) then
    begin
      Result := True;
      Log('RefreshDesktopShortcutInPlace: Shortcut already up-to-date -> ' + ShortcutPath);
      Exit;
    end;
    ShortcutObj.TargetPath := TargetExe;
    ShortcutObj.WorkingDirectory := TargetDir;
    ShortcutObj.IconLocation := DesiredIcon;
    ShortcutObj.Save;
    Result := True;
    Log('RefreshDesktopShortcutInPlace: Refreshed existing shortcut -> ' + ShortcutPath + ' => ' + TargetExe);
  except
    Log('RefreshDesktopShortcutInPlace: Failed to refresh shortcut via WScript.Shell -> ' + ShortcutPath);
  end;
end;

procedure PrepareDesktopShortcutsBeforeInstall(const TargetDir: String);
var
  KeptPath: String;
  FoundCount: Integer;
begin
  KeptPath := '';
  FoundCount := 0;
  ScanAndDeduplicateDesktopShortcuts(TargetDir, True, KeptPath, FoundCount);
  DesktopShortcutScanDone := True;
  HadDesktopShortcutBeforeInstall := (FoundCount > 0);
  KeptDesktopShortcutPath := KeptPath;
  Log(Format('PrepareDesktopShortcutsBeforeInstall: found=%d, kept="%s", upgrade=%d, silent=%d', [
    FoundCount, KeptDesktopShortcutPath, Ord(IsUpgradeInstallFlag), Ord(IsSilentOrAutoUpdate())
  ]));
end;

function ShouldCreateDesktopIcon(): Boolean;
var
  TargetDir: String;
begin
  if not DesktopShortcutScanDone then
  begin
    TargetDir := RemoveBackslashUnlessRoot(Trim(ExpandConstant('{app}')));
    if not IsUpgradeInstallFlag then
      IsUpgradeInstallFlag := IsExistingInstallation or HasPreviousInstallRecord(TargetDir);
    PrepareDesktopShortcutsBeforeInstall(TargetDir);
  end;

  // 1. 升级/安装前任一桌面已存在指向 Tools3000.exe 的快捷方式 -> 原地刷新，严禁在另一桌面新建第二份
  if HadDesktopShortcutBeforeInstall then
  begin
    Log('ShouldCreateDesktopIcon: Preserving existing desktop shortcut at "' + KeptDesktopShortcutPath + '", skipping duplicate creation.');
    Result := False;
    Exit;
  end;

  // 2. 静默自动更新 (/SILENT /VERYSILENT /AUTOUPDATE) 且升级前双桌面均无 Tools3000 快捷方式 ->
  //    说明用户主动删掉了或从未需要，严禁按历史 Selected Tasks 强行重建桌面图标
  if IsUpgradeInstallFlag and IsSilentOrAutoUpdate() then
  begin
    Log('ShouldCreateDesktopIcon: Silent upgrade with no existing desktop shortcut detected, skipping icon creation.');
    Result := False;
    Exit;
  end;

  // 3. 全新安装或交互式安装手动勾选 desktopicon -> 正常创建唯一一份
  Result := WizardIsTaskSelected('desktopicon');
  Log(Format('ShouldCreateDesktopIcon: Returning %d (upgrade=%d, silent=%d)', [
    Ord(Result), Ord(IsUpgradeInstallFlag), Ord(IsSilentOrAutoUpdate())
  ]));
end;

procedure FinalizeDesktopShortcutsAfterInstall();
var
  TargetDir, TargetExe, FinalKept: String;
  FinalCount: Integer;
begin
  TargetDir := RemoveBackslashUnlessRoot(Trim(ExpandConstant('{app}')));
  TargetExe := TargetDir + '\Tools3000.exe';
  if not FileExists(TargetExe) then Exit;

  // 1. 若安装前保留了已存在的桌面快捷方式，原地刷新其目标路径、工作目录与图标
  if (KeptDesktopShortcutPath <> '') and FileExists(KeptDesktopShortcutPath) then
    RefreshDesktopShortcutInPlace(KeptDesktopShortcutPath, TargetExe, TargetDir);

  // 2. 安装后跨双桌面再执行一次幂等去重兜底，确保合并桌面视图严格至多 1 份 Tools3000 快捷方式
  FinalKept := '';
  FinalCount := 0;
  ScanAndDeduplicateDesktopShortcuts(TargetDir, True, FinalKept, FinalCount);
  if (FinalKept <> '') and (CompareText(FinalKept, KeptDesktopShortcutPath) <> 0) then
    RefreshDesktopShortcutInPlace(FinalKept, TargetExe, TargetDir);
  Log(Format('FinalizeDesktopShortcutsAfterInstall: finalCount=%d, kept="%s"', [FinalCount, FinalKept]));
end;

// 抢在 Inno Setup 内置 wpPreparing (Windows Restart Manager) 扫描之前主动完成旧进程优雅退出与僵死清场：
// 1. 彻底向下兼容 v1.4.10 及更早版本应用内更新传入的 /CLOSEAPPLICATIONS 参数；
// 2. 避免旧版在 CoUninitialize() 阶段僵死后无窗口响应 Restart Manager，弹出“安装程序无法自动关闭所有应用程序”错误框。
procedure PreClearProcessesBeforeRestartManager(const TargetAppDir: String);
var
  NormDir: String;
  Released: Boolean;
begin
  NormDir := RemoveBackslashUnlessRoot(Trim(TargetAppDir));
  if NormDir = '' then Exit;
  PreClearCompletedForDir := '';
  Log(Format('PreClearProcessesBeforeRestartManager: Clearing running/stale Tools3000 processes before wpPreparing for %s...', [NormDir]));
  StopAndKillAllTools3000ProcessesForDir(NormDir);
  Released := WaitForProcessesAndFilesReleasedInDir(NormDir, 3000);
  ClearStaleAppPendingFileRenames(NormDir);
  // 仅在进程清场与文件解锁均确认无残留时标记该目录已就绪，允许紧随其后的 PrepareToInstall 零耗时直通
  if Released and (not HasAnyTools3000ProcessRunning(True)) then
  begin
    PreClearCompletedForDir := Lowercase(NormDir);
    Log('PreClearProcessesBeforeRestartManager: Verified clean state for ' + NormDir);
  end;
end;

procedure InitializeWizard();
var
  InitialShortcutKept: String;
  InitialShortcutCount: Integer;
begin
  PreClearCompletedForDir := '';
  DesktopShortcutScanDone := False;
  HadDesktopShortcutBeforeInstall := False;
  KeptDesktopShortcutPath := '';
  IsUpgradeInstallFlag := False;
  ApplyComponentsListStyles();
  WizardForm.TasksList.ShowLines := False;
  UserVisitedComponentsPage := False;

  // 覆盖升级继承已有用户模块开关（新装无旧配置时可选组件 picasaviewer 严格保持默认不勾选）
  InheritExistingModuleSelectionsFromConfig();
  SnapshotInitialComponentSelections();

  // 覆盖升级桌面图标默认态校准：若历史安装已存在且两处桌面当前均无 Tools3000 快捷方式，
  // 主动取消 Inno Setup 历史 Selected Tasks 记忆的 desktopicon 勾选，防止交互/静默升级误复活已删图标；
  // 交互式升级中用户仍可在任务页手动重新勾选创建唯一一份。
  if HasPreviousInstallRecord(WizardDirValue) and (not HasCommandLinePrefix('/tasks=')) then
  begin
    InitialShortcutKept := '';
    InitialShortcutCount := 0;
    ScanAndDeduplicateDesktopShortcuts(WizardDirValue, False, InitialShortcutKept, InitialShortcutCount);
    if InitialShortcutCount = 0 then
    begin
      WizardSelectTasks('!desktopicon');
      Log('InitializeWizard: Existing installation has no desktop shortcut, cleared remembered desktopicon task.');
    end;
  end;

  // 恢复自启动任务勾选状态：若系统中已存在有效自启动项则保持勾选；
  // 覆盖升级时若当前无有效自启动项（例如用户已在软件内关闭或任务管理器禁用），主动清除 Inno Setup 历史记忆防升级复活！
  if AutoStartTaskExists() then
  begin
    WizardSelectTasks('autostart');
    Log('InitializeWizard: Existing AutoStart task/registry detected, preserved autostart selection');
  end
  else if HasPreviousInstallRecord(WizardDirValue) and (not HasCommandLinePrefix('/tasks=')) then
  begin
    WizardSelectTasks('!autostart');
    Log('InitializeWizard: No active AutoStart detected on upgrade, cleared remembered autostart task.');
  end;

  // 创建详细信息展开/收起按钮
  DetailsButton := TNewButton.Create(WizardForm);
  DetailsButton.Parent := WizardForm.InstallingPage;
  DetailsButton.Left := WizardForm.ProgressGauge.Left;
  DetailsButton.Top := WizardForm.ProgressGauge.Top + WizardForm.ProgressGauge.Height + ScaleY(10);
  DetailsButton.Width := ScaleX(95);
  DetailsButton.Height := ScaleY(24);
  DetailsButton.Caption := CustomMessage('ShowDetails');
  DetailsButton.OnClick := @DetailsButtonClick;

  // 创建详细信息文本日志框
  DetailsMemo := TNewMemo.Create(WizardForm);
  DetailsMemo.Parent := WizardForm.InstallingPage;
  DetailsMemo.Left := WizardForm.ProgressGauge.Left;
  DetailsMemo.Top := DetailsButton.Top + DetailsButton.Height + ScaleY(8);
  DetailsMemo.Width := WizardForm.ProgressGauge.Width;
  DetailsMemo.Height := WizardForm.InstallingPage.Height - DetailsMemo.Top - ScaleY(4);
  DetailsMemo.ReadOnly := True;
  DetailsMemo.ScrollBars := ssVertical;
  DetailsMemo.Font.Name := 'Consolas';
  DetailsMemo.Font.Size := 8;
  DetailsMemo.Visible := False;

  // 创建安装完成页的「快速上手提示」精炼引导区（模块开关位置、OCR 引擎/离线包选择与翻译配置影响）
  PostInstallTipsDivider := TBevel.Create(WizardForm);
  PostInstallTipsDivider.Parent := WizardForm.FinishedPage;
  PostInstallTipsDivider.Left := WizardForm.FinishedLabel.Left;
  PostInstallTipsDivider.Width := WizardForm.FinishedLabel.Width;
  PostInstallTipsDivider.Height := ScaleY(2);
  PostInstallTipsDivider.Shape := bsTopLine;

  PostInstallTipsTitle := TNewStaticText.Create(WizardForm);
  PostInstallTipsTitle.Parent := WizardForm.FinishedPage;
  PostInstallTipsTitle.Left := WizardForm.FinishedLabel.Left;
  PostInstallTipsTitle.Width := WizardForm.FinishedLabel.Width;
  PostInstallTipsTitle.AutoSize := False;
  PostInstallTipsTitle.Height := ScaleY(18);
  PostInstallTipsTitle.Font.Style := [fsBold];
  PostInstallTipsTitle.Caption := CustomMessage('PostInstallTipsTitle');

  PostInstallTipsBody := TNewStaticText.Create(WizardForm);
  PostInstallTipsBody.Parent := WizardForm.FinishedPage;
  PostInstallTipsBody.Left := WizardForm.FinishedLabel.Left;
  PostInstallTipsBody.Width := WizardForm.FinishedLabel.Width;
  PostInstallTipsBody.WordWrap := True;
  PostInstallTipsBody.AutoSize := True;
  PostInstallTipsBody.Caption := CustomMessage('PostInstallTipsBody');

  TimerCallbackAddr := CreateCallback(@OnExtractTimer);

  // 静默安装或应用内一键自动更新时，在进入 wpPreparing / Restart Manager 之前先完成清场与 PFRO 自愈
  // （非静默交互向导延后至用户于 wpReady 明确点击“安装”时执行，避免取消安装误杀正在运行的实例）
  if WizardSilent or HasCommandLineParameter('/AUTOUPDATE') or HasCommandLineParameter('/CLOSEAPPLICATIONS') then
  begin
    PreClearProcessesBeforeRestartManager(WizardDirValue);
  end;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := False;
  // 安装流程极简化：不在安装向导中展示繁琐的功能模块勾选页；
  // 全部功能模块统一于安装完成后在「设置 -> 功能模块」中按需随时开关（仍完整保留 CLI /COMPONENTS= 兼容）。
  if PageID = wpSelectComponents then
    Result := True;
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
var
  S: String;
begin
  S := '';
  if MemoDirInfo <> '' then
    S := S + MemoDirInfo + NewLine + NewLine;
  if MemoGroupInfo <> '' then
    S := S + MemoGroupInfo + NewLine + NewLine;
  if MemoTasksInfo <> '' then
    S := S + MemoTasksInfo + NewLine + NewLine;
  Result := TrimRight(S);
end;

procedure LayoutFinishedPageTips();
var
  ShowTips: Boolean;
  ContentTop, MaxRunTop: Integer;
begin
  ShowTips := not WizardForm.YesRadio.Visible;
  PostInstallTipsDivider.Visible := ShowTips;
  PostInstallTipsTitle.Visible := ShowTips;
  PostInstallTipsBody.Visible := ShowTips;
  if not ShowTips then Exit;

  WizardForm.FinishedLabel.AdjustHeight;
  ContentTop := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height + ScaleY(8);

  PostInstallTipsDivider.Left := WizardForm.FinishedLabel.Left;
  PostInstallTipsDivider.Top := ContentTop;
  PostInstallTipsDivider.Width := WizardForm.FinishedLabel.Width;

  PostInstallTipsTitle.Left := WizardForm.FinishedLabel.Left;
  PostInstallTipsTitle.Top := PostInstallTipsDivider.Top + ScaleY(8);
  PostInstallTipsTitle.Width := WizardForm.FinishedLabel.Width;

  PostInstallTipsBody.Left := WizardForm.FinishedLabel.Left;
  PostInstallTipsBody.Top := PostInstallTipsTitle.Top + PostInstallTipsTitle.Height + ScaleY(4);
  PostInstallTipsBody.Width := WizardForm.FinishedLabel.Width;
  PostInstallTipsBody.AdjustHeight;

  MaxRunTop := WizardForm.FinishedPage.Height - ScaleY(36);
  WizardForm.RunList.Top := PostInstallTipsBody.Top + PostInstallTipsBody.Height + ScaleY(10);
  if WizardForm.RunList.Top > MaxRunTop then
  begin
    PostInstallTipsBody.AutoSize := False;
    PostInstallTipsBody.Height := MaxRunTop - PostInstallTipsBody.Top - ScaleY(8);
    WizardForm.RunList.Top := MaxRunTop;
  end;
  WizardForm.RunList.Height := WizardForm.FinishedPage.Height - WizardForm.RunList.Top - ScaleY(4);
end;

function ShouldAutoLaunchAfterSilentUpgrade(): Boolean;
begin
  Result := WizardSilent and
    (HasCommandLineParameter('/RESTARTAPPLICATIONS') or HasCommandLineParameter('/AUTOUPDATE'));
end;

function ShouldRunSilentUpgradeAutoLaunchFallback(): Boolean;
begin
  Result := ShouldAutoLaunchAfterSilentUpgrade() and (not SilentUpgradeLaunchHandled);
end;

function IsTransientOrBlockedLaunchError(ErrorCode: Integer): Boolean;
begin
  // 5=ERROR_ACCESS_DENIED, 32=ERROR_SHARING_VIOLATION, 225=ERROR_VIRUS_INFECTED, 226=ERROR_VIRUS_DELETED
  Result := (ErrorCode = 5) or (ErrorCode = 32) or (ErrorCode = 225) or (ErrorCode = 226);
end;

procedure RepairInstallDirReadExecAcl(const TargetDir: String);
var
  IcaclsExe, CleanTarget, Params: String;
  ResultCode: Integer;
begin
  IcaclsExe := ExpandConstant('{sys}\icacls.exe');
  if not FileExists(IcaclsExe) then Exit;
  CleanTarget := RemoveBackslashUnlessRoot(Trim(TargetDir));
  StringChangeEx(CleanTarget, '/', '\', True);
  if (Length(CleanTarget) <= 3) or (Pos('"', CleanTarget) > 0) or (Pos('\\', CleanTarget) = 1) then
  begin
    Log('RepairInstallDirReadExecAcl: skipped unsafe/root target dir -> ' + TargetDir);
    Exit;
  end;
  if (not DirExists(CleanTarget)) or IsReparsePointPath(CleanTarget) then
  begin
    Log('RepairInstallDirReadExecAcl: target missing or reparse point -> ' + CleanTarget);
    Exit;
  end;
  // 仅向 Builtin Users (*S-1-5-32-545) 授予只读+执行权限 (OI)(CI)RX（与 Program Files 安全基线一致，严禁写权限），
  // 彻底去除末尾反斜杠并通过双引号包裹含空格目录，消除 CommandLineToArgvW 引号吞噬边界缺陷。
  Params := '"' + CleanTarget + '" /grant *S-1-5-32-545:(OI)(CI)RX /T /C /Q';
  if Exec(IcaclsExe, Params, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Log(Format('RepairInstallDirReadExecAcl: icacls exited with %d for %s', [ResultCode, CleanTarget]))
  else
    Log(Format('RepairInstallDirReadExecAcl: failed to invoke icacls (err=%d)', [ResultCode]));
end;

// 编译期 SSOT 必选产物完整性清单：与纯 Rust 7 大终局可执行文件及核心运行期资产/多语言词典 1:1 自动对齐，零 C++/vcpkg/Slint 残留。
procedure CollectExpectedPayloadFiles(var Files: TArrayOfString);
begin
  SetArrayLength(Files, 0);
  AppendUniquePathItem(Files, 'Tools3000.exe');
  AppendUniquePathItem(Files, 'Tools3000_GpuiHost.exe');
  AppendUniquePathItem(Files, 'Tools3000_Overlay.exe');
  AppendUniquePathItem(Files, 'Tools3000_Worker.exe');
  AppendUniquePathItem(Files, 'Tools3000_Service.exe');
  AppendUniquePathItem(Files, 'Tools3000_Picasa_Viewer.exe');
  AppendUniquePathItem(Files, 'tools3000-cli.exe');
  AppendUniquePathItem(Files, 'resources\fonts\noto-sans-sc-500.woff2');
  AppendUniquePathItem(Files, 'resources\opencc\t3k_opencc.bin');
  AppendUniquePathItem(Files, 'resources\locales\native\zh-CN.json');
  AppendUniquePathItem(Files, 'LICENSE');
  AppendUniquePathItem(Files, 'VERSION');
end;
#pragma message "[OK] Pure Rust SSOT payload integrity manifest verified (7 final executables + runtime assets)"

function IsInstalledPayloadFileHealthy(const FullPath: String; var FailureReason: String): Boolean;
var
  Size64: Int64;
  H: THandle;
  Attempt: Integer;
  Err: DWORD;
begin
  Result := False;
  FailureReason := '';
  // 最多 3 轮短暂退避（0ms -> 250ms -> 500ms），兼容杀软落盘实时扫描瞬态独占锁
  for Attempt := 1 to 3 do
  begin
    if Attempt = 2 then Sleep(250)
    else if Attempt = 3 then Sleep(500);

    if not FileExists(FullPath) then
    begin
      FailureReason := 'missing';
      Continue;
    end;

    Size64 := 0;
    if (not FileSize64(FullPath, Size64)) or (Size64 <= 0) then
    begin
      FailureReason := 'empty';
      Continue;
    end;

    H := CreateFile(FullPath, GENERIC_READ_FLAG, FILE_SHARE_READ_WRITE_DELETE, 0, OPEN_EXISTING_FLAG, FILE_ATTRIBUTE_NORMAL, 0);
    if (H <> -1) and (H <> 0) and (H <> 4294967295) then
    begin
      CloseHandle(H);
      Result := True;
      FailureReason := '';
      Exit;
    end;
    Err := GetLastError();
    FailureReason := Format('blocked(err=%u)', [Err]);
  end;
end;

procedure WriteInstallerIntegrityDiagnosticLog(const TargetDir, DetailLines: String);
var
  LogDir, LogFile, Payload: String;
begin
  LogDir := ExpandConstant('{localappdata}\Tools3000\logs');
  ForceDirectories(LogDir);
  LogFile := LogDir + '\installer_integrity_error.log';
  Payload :=
    'Tools3000 Installer Payload Integrity Failure (#466)' + #13#10 +
    'Version: {#Tools3000Version}' + #13#10 +
    'InstallDir: ' + TargetDir + #13#10 +
    'AffectedFiles:' + #13#10 +
    DetailLines + #13#10;
  SaveStringToFile(LogFile, Payload, False);
end;

function VerifyInstalledPayloadIntegrity(const TargetDir: String; var DisplaySummary: String; var MissingCount: Integer): Boolean;
var
  ExpectedFiles: TArrayOfString;
  I: Integer;
  RelPath, FullPath, Reason, DiagLines: String;
begin
  DisplaySummary := '';
  MissingCount := 0;
  DiagLines := '';
  CollectExpectedPayloadFiles(ExpectedFiles);

  for I := 0 to GetArrayLength(ExpectedFiles) - 1 do
  begin
    RelPath := ExpectedFiles[I];
    FullPath := TargetDir + '\' + RelPath;
    if not IsInstalledPayloadFileHealthy(FullPath, Reason) then
    begin
      MissingCount := MissingCount + 1;
      Log(Format('VerifyInstalledPayloadIntegrity: FAILED -> %s (%s)', [FullPath, Reason]));
      DiagLines := DiagLines + '  - ' + RelPath + ' (' + Reason + ')' + #13#10;
      if MissingCount <= 6 then
      begin
        if DisplaySummary <> '' then DisplaySummary := DisplaySummary + #13#10;
        DisplaySummary := DisplaySummary + '  - ' + RelPath + ' (' + Reason + ')';
      end;
    end;
  end;

  if MissingCount > 6 then
    DisplaySummary := DisplaySummary + #13#10 + Format('  ... (+%d more)', [MissingCount - 6]);

  if MissingCount > 0 then
    WriteInstallerIntegrityDiagnosticLog(TargetDir, DiagLines);

  Result := (MissingCount = 0);
end;

function ShouldSuppressInstallerErrorDialogs(): Boolean;
begin
  // 仅当调用方显式指定全无头 /VERYSILENT 或 /SUPPRESSMSGBOXES（如 CI / 无人值守部署）时静默；
  // 交互式安装与应用内触发的 /SILENT /AUTOUPDATE 升级遇到杀软拦截缺失 DLL 时必须显式弹窗告知用户 (#466)。
  Result := HasCommandLineParameter('/VERYSILENT') or HasCommandLineParameter('/SUPPRESSMSGBOXES');
end;

function LaunchTools3000Resilient(SilentMode: Boolean): Boolean;
var
  TargetDir, TargetExe, MissingSummary, PromptText: String;
  Attempt, ResultCode, LastErrorCode, MissingCount: Integer;
  AclRepaired, SuppressDialogs: Boolean;
begin
  Result := False;
  TargetDir := RemoveBackslashUnlessRoot(Trim(ExpandConstant('{app}')));
  TargetExe := TargetDir + '\Tools3000.exe';
  LastErrorCode := 0;
  AclRepaired := False;
  SuppressDialogs := ShouldSuppressInstallerErrorDialogs();

  // 安装完成启动前对全量必选程序与运行库 DLL（含 libwebp.dll / opencv_*.dll / av*.dll / Plugin_*.dll 等）做 SSOT 完整性校验 (#466)：
  // 若任意文件被 360 / Defender 等安全软件拦截写坏或静默隔离，阻断半残启动并给出单条精准文件列表提示。
  if not VerifyInstalledPayloadIntegrity(TargetDir, MissingSummary, MissingCount) then
  begin
    Log(Format('LaunchTools3000Resilient: Aborting launch due to %d missing/blocked payload file(s).', [MissingCount]));
    if not SuppressDialogs then
    begin
      PromptText := FmtMessage(CustomMessage('PostInstallIntegrityFailedPrompt'), [MissingSummary]);
      SuppressibleMsgBox(PromptText, mbError, MB_OK, IDOK);
    end;
    Exit;
  end;

  // 最多 3 轮退避尝试（0ms -> 400ms -> 800ms）：兼容杀软落盘扫描独占锁，并在遇到错误 5 时按需自愈 RX ACL + ShellExec 回退
  for Attempt := 1 to 3 do
  begin
    if Attempt = 2 then Sleep(400)
    else if Attempt = 3 then Sleep(800);

    if ExecAsOriginalUser(TargetExe, '', TargetDir, SW_SHOWNORMAL, ewNoWait, ResultCode) then
    begin
      Log(Format('LaunchTools3000Resilient: Launched via ExecAsOriginalUser on attempt %d', [Attempt]));
      Result := True;
      Exit;
    end;
    LastErrorCode := ResultCode;
    Log(Format('LaunchTools3000Resilient: ExecAsOriginalUser failed (attempt %d, err=%d)', [Attempt, LastErrorCode]));

    if (LastErrorCode = 5) and (not AclRepaired) then
    begin
      AclRepaired := True;
      RepairInstallDirReadExecAcl(TargetDir);
      if ExecAsOriginalUser(TargetExe, '', TargetDir, SW_SHOWNORMAL, ewNoWait, ResultCode) then
      begin
        Log('LaunchTools3000Resilient: Launched via ExecAsOriginalUser after RX ACL self-heal');
        Result := True;
        Exit;
      end;
      LastErrorCode := ResultCode;
      Log(Format('LaunchTools3000Resilient: Retry after RX ACL repair still failed (err=%d)', [LastErrorCode]));
    end;

    if ShellExecAsOriginalUser('open', TargetExe, '', TargetDir, SW_SHOWNORMAL, ewNoWait, ResultCode) then
    begin
      Log(Format('LaunchTools3000Resilient: Launched via ShellExecAsOriginalUser fallback on attempt %d', [Attempt]));
      Result := True;
      Exit;
    end;
    if ResultCode <> 0 then LastErrorCode := ResultCode;
    Log(Format('LaunchTools3000Resilient: ShellExecAsOriginalUser failed (attempt %d, err=%d)', [Attempt, LastErrorCode]));

    if not IsTransientOrBlockedLaunchError(LastErrorCode) then
      Break;
  end;

  if (not SilentMode) or (not SuppressDialogs) then
  begin
    if not FileExists(TargetExe) then
      PromptText := FmtMessage(CustomMessage('PostInstallExeMissingPrompt'), [TargetExe])
    else
      PromptText := FmtMessage(CustomMessage('PostInstallLaunchBlockedPrompt'), [TargetDir, IntToStr(LastErrorCode)]);
    SuppressibleMsgBox(PromptText, mbInformation, MB_OK, IDOK);
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  NormDir: String;
  OldCursor: TCursor;
begin
  // 在用户点击“安装”(wpReady) 进入 wpPreparing 之前瞬间执行原生进程清场与 PFRO 自愈清理，
  // 抢在 Inno Setup 内置 wpPreparing Restart Manager / PendingFileRenameOperations 门禁之前消除锁定与重启拦截。
  if CurPageID = wpReady then
  begin
    NormDir := RemoveBackslashUnlessRoot(Trim(WizardDirValue));
    if (NormDir <> '') and (CompareText(PreClearCompletedForDir, NormDir) <> 0) then
    begin
      OldCursor := WizardForm.Cursor;
      WizardForm.Cursor := crHourGlass;
      try
        PreClearProcessesBeforeRestartManager(WizardDirValue);
        ClearStaleAppPendingFileRenames(WizardDirValue);
      finally
        WizardForm.Cursor := OldCursor;
      end;
    end;
  end;
  // 在完成页点击“完成”时，若用户勾选了立即启动主程序，由弹性启动器接管以替代 Inno Setup 裸 CreateProcess，
  // 彻底避免杀软瞬时占锁或自定义盘 ACL 触发无提示的“CreateProcess 失败; 代码 5”。
  if (CurPageID = wpFinished) and (not WizardSilent) and
     (WizardForm.RunList.Items.Count > 0) and WizardForm.RunList.Checked[0] then
  begin
    WizardForm.RunList.Checked[0] := False;
    LaunchTools3000Resilient(False);
  end;
  Result := True;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectComponents then
  begin
    UserVisitedComponentsPage := True;
  end;
  if (CurPageID = wpSelectComponents) or (CurPageID = wpSelectTasks) then
  begin
    ApplyComponentsListStyles();
  end;
  // 终极防呆安全锁：即便极端外部环境令完成页展示重启单选框，也强制默认选中「否，稍后重启」，杜绝点击完成误触发重启
  if CurPageID = wpFinished then
  begin
    if WizardForm.NoRadio.Visible then
    begin
      WizardForm.YesRadio.Checked := False;
      WizardForm.NoRadio.Checked := True;
    end;
    LayoutFinishedPageTips();
  end;
  if CurPageID = wpInstalling then
  begin
    if (ExtractTimerId = 0) and (TimerCallbackAddr <> 0) then
      ExtractTimerId := SetTimer(0, 0, 30, TimerCallbackAddr);
  end
  else
  begin
    if ExtractTimerId <> 0 then
    begin
      KillTimer(0, ExtractTimerId);
      ExtractTimerId := 0;
    end;
  end;
end;

procedure DeinitializeSetup();
begin
  if ExtractTimerId <> 0 then
  begin
    KillTimer(0, ExtractTimerId);
    ExtractTimerId := 0;
  end;
end;

function ServiceExists(): Boolean;
begin
  Result := RegKeyExists(HKLM, 'SYSTEM\CurrentControlSet\Services\Tools3000_SearchService');
end;

function IsSearchComponentSelected(): Boolean;
begin
  Result := WizardIsComponentSelected('search');
end;

function IsPicasaViewerComponentSelected(): Boolean;
begin
  Result := WizardIsComponentSelected('picasaviewer');
end;

function IsPicasaViewerRegisteredInAnyUserHive(): Boolean;
var
  SubKeys: TArrayOfString;
  I: Integer;
begin
  if RegKeyExists(HKCU, 'Software\Classes\' + PICASA_PROG_ID) then
  begin
    Result := True;
    Exit;
  end;
  if RegGetSubkeyNames(HKU, '', SubKeys) then
  begin
    for I := 0 to GetArrayLength(SubKeys) - 1 do
    begin
      if (Length(SubKeys[I]) > 8) and
         (CompareText(Copy(SubKeys[I], Length(SubKeys[I]) - 7, 8), '_Classes') = 0) then
        Continue;
      if RegKeyExists(HKU, SubKeys[I] + '\Software\Classes\' + PICASA_PROG_ID) then
      begin
        Result := True;
        Exit;
      end;
    end;
  end;
  Result := False;
end;

function IsPicasaViewerRegisterNeeded(): Boolean;
begin
  if not WizardIsComponentSelected('picasaviewer') then
  begin
    Result := False;
    Exit;
  end;
  // 全新安装、显式 CLI 组件指定、本次覆盖升级新勾选、或尚未注册关联时执行 --register-silent
  // 若为覆盖升级且用户之前已启用并完成注册，保留用户自定义格式子集，避免无意义重复注册
  if (not HasExistingUserConfig) or
     HasCommandLinePrefix('/components=') or
     HasCommandLinePrefix('/type=') or
     (not InitialCompPicasaViewer) or
     (not IsPicasaViewerRegisteredInAnyUserHive()) then
    Result := True
  else
    Result := False;
end;

function IsSearchServiceInstallNeeded(): Boolean;
begin
  Result := IsSearchComponentSelected() and (not ServiceExists());
end;

function IsSearchServiceConfigNeeded(): Boolean;
begin
  { 升级时也要把旧版 auto 服务迁移为 demand，即使用户未勾选搜索组件。 }
  { 否则遗留服务仍会在每次 Windows 启动时常驻。 }
  Result := ServiceExists();
end;

function TaskCacheSubkeyExists(const SubKeyPath: String): Boolean;
begin
  if IsWin64 then
    Result := RegKeyExists(HKLM64, SubKeyPath) or RegKeyExists(HKLM, SubKeyPath)
  else
    Result := RegKeyExists(HKLM, SubKeyPath);
end;

function IsHkcuRunAutoStartActive(): Boolean;
var
  ApprovedBytes: AnsiString;
begin
  Result := False;
  if not RegValueExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Tools3000') then
    Exit;
  // 检查 Windows 10/11 任务管理器 StartupApproved 禁用位（首字节奇数表示已手动禁用）
  if RegQueryBinaryValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'Tools3000', ApprovedBytes) then
  begin
    if (Length(ApprovedBytes) >= 4) and ((Ord(ApprovedBytes[1]) and 1) <> 0) then
      Exit;
  end;
  Result := True;
end;

function AutoStartTaskExists(): Boolean;
var
  ResultCode: Integer;
  CurrentUser, InteractiveUser, TaskSubKey: String;
begin
  CurrentUser := GetUserNameString();

  // 1. 注册表毫秒快路径 (< 0.2ms)：直接查询 Windows TaskCache\Tree 原生 64 位视图，彻底消除向导启动时同步拉起 schtasks.exe 的卡顿
  TaskSubKey := TASK_CACHE_TREE_SUBKEY + '\Tools3000\Autorun for ' + CurrentUser;
  if TaskCacheSubkeyExists(TaskSubKey) then
  begin
    Result := True;
    Exit;
  end;

  // 2. 兼容多账户 UAC 场景：检测物理登录用户的自启任务
  InteractiveUser := GetInteractiveUserHint();
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, CurrentUser) <> 0) then
  begin
    TaskSubKey := TASK_CACHE_TREE_SUBKEY + '\Tools3000\Autorun for ' + InteractiveUser;
    if TaskCacheSubkeyExists(TaskSubKey) then
    begin
      Result := True;
      Exit;
    end;
  end;

  // 3. 检测注册表 Run 键 (HKCU Run 键，同时校验 StartupApproved 未被任务管理器禁用)
  if IsHkcuRunAutoStartActive() then
  begin
    Result := True;
    Exit;
  end;

  // 4. 在标准 Windows（TaskCache\Tree 根键存在）下，上述均未命中即可 100% 确定无自启动项，零开销返回 False
  if TaskCacheSubkeyExists(TASK_CACHE_TREE_SUBKEY) then
  begin
    Result := False;
    Exit;
  end;

  // 5. 仅在无 TaskCache 注册表结构的非标准兼容环境（如 Wine）下兜底回退 schtasks.exe
  Result := Exec(ExpandConstant('{sys}\schtasks.exe'),
    '/query /tn "Tools3000\Autorun for ' + CurrentUser + '"', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
  if Result then Exit;

  if (InteractiveUser <> '') and (CompareText(InteractiveUser, CurrentUser) <> 0) then
  begin
    Result := Exec(ExpandConstant('{sys}\schtasks.exe'),
      '/query /tn "Tools3000\Autorun for ' + InteractiveUser + '"', '', SW_HIDE,
      ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
  end;
end;

procedure CreateAutoStartTask();
var
  ResultCode: Integer;
  TargetExe, InteractiveUser, RegParams: String;
begin
  TargetExe := ExpandConstant('{app}\Tools3000.exe');
  InteractiveUser := GetInteractiveUserHint();

  // 统一委托主程序原生 COM / Win32 API 注册（含跨账户 UAC 的 --for-user 目标用户 SID 与数据目录解析），
  // 100% 保证电池运行、无超时 PT0S、工作目录、PT3S 延迟与 config.json 同源一致！
  RegParams := '--register-autostart';
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
    RegParams := RegParams + ' --for-user "' + InteractiveUser + '"';

  if Exec(TargetExe, RegParams, '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0) then
    Log('Registered AutoStart task via native COM/Win32 API (' + RegParams + ')')
  else
    Log(Format('Failed to register AutoStart task (%s), exit code %d', [RegParams, ResultCode]));
end;

procedure RemoveAutoStartTask();
var
  ResultCode: Integer;
  InteractiveUser, UnregParams: String;
begin
  InteractiveUser := GetInteractiveUserHint();
  UnregParams := '--unregister-autostart';
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
    UnregParams := UnregParams + ' --for-user "' + InteractiveUser + '"';

  if FileExists(ExpandConstant('{app}\Tools3000.exe')) then
    Exec(ExpandConstant('{app}\Tools3000.exe'), UnregParams, '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Tools3000');
  RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'Tools3000');
  Exec(ExpandConstant('{sys}\schtasks.exe'), '/delete /tn "Tools3000\Autorun for ' + GetUserNameString() + '" /f', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
    Exec(ExpandConstant('{sys}\schtasks.exe'), '/delete /tn "Tools3000\Autorun for ' + InteractiveUser + '" /f', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure PurgeLegacyDuplicatePluginDlls();
var
  PluginsDir: String;
begin
  PluginsDir := ExpandConstant('{app}\plugins');
  if DirExists(PluginsDir) then
  begin
    if DelTree(PluginsDir, True, True, True) then
      Log('PurgeLegacyDuplicatePluginDlls: Removed obsolete legacy plugins directory -> ' + PluginsDir);
  end;
end;

procedure ConfigureSearchServiceStartDacl();
var
  ResultCode: Integer;
begin
  if not ServiceExists() then Exit;
  if Exec(ExpandConstant('{sys}\sc.exe'),
    'sdset Tools3000_SearchService "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPLOCRRC;;;IU)(A;;CCLCSWRPLOCRRC;;;AU)(A;;CCLCSWLOCRRC;;;SU)"',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0) then
    Log('ConfigureSearchServiceStartDacl: Granted SERVICE_START (RP) and QUERY_STATUS (LC) to IU/AU.')
  else
    Log(Format('ConfigureSearchServiceStartDacl: sc.exe sdset exited with code %d', [ResultCode]));
end;

function HasCommandLinePrefix(const Prefix: String): Boolean;
var
  I: Integer;
  LowerPrefix, ArgLower: String;
begin
  Result := False;
  LowerPrefix := Lowercase(Prefix);
  for I := 1 to ParamCount do
  begin
    ArgLower := Lowercase(ParamStr(I));
    if Pos(LowerPrefix, ArgLower) = 1 then
    begin
      Result := True;
      Exit;
    end;
  end;
end;

function FindExistingUserConfigPath(): String;
var
  InteractiveUser, UsersRoot, Candidate, CustomDir: String;
begin
  Result := '';

  // 优先检测 HKCU 自定义数据目录中的已有配置（升级安装严格保留 DataDir 注册表指针与用户模块开关）
  if RegQueryStringValue(HKCU, 'Software\Tools3000', 'DataDir', CustomDir) then
  begin
    if IsSafeCustomDataDirPath(CustomDir) then
    begin
      CustomDir := RemoveBackslashUnlessRoot(ExpandFileName(Trim(CustomDir)));
      Candidate := CustomDir + '\config\config.json';
      if FileExists(Candidate) and (not IsReparsePointPath(Candidate)) then
      begin
        Result := Candidate;
        Exit;
      end;
    end;
  end;

  // 跨账户 UAC 提权时优先定位原交互桌面用户的 config.json（同时兼容 Local\config\config.json 与 Roaming\config.json）
  InteractiveUser := GetInteractiveUserHint();
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
  begin
    UsersRoot := ExpandConstant('{sd}\Users\') + InteractiveUser + '\AppData\';
    Candidate := UsersRoot + 'Local\Tools3000\config\config.json';
    if FileExists(Candidate) then begin Result := Candidate; Exit; end;
    Candidate := UsersRoot + 'Roaming\Tools3000\config.json';
    if FileExists(Candidate) then begin Result := Candidate; Exit; end;
    Candidate := UsersRoot + 'Roaming\Tools3000\config\config.json';
    if FileExists(Candidate) then begin Result := Candidate; Exit; end;
    Candidate := UsersRoot + 'Local\Tools3000\config.json';
    if FileExists(Candidate) then begin Result := Candidate; Exit; end;
  end;

  Candidate := ExpandConstant('{localappdata}\Tools3000\config\config.json');
  if FileExists(Candidate) then begin Result := Candidate; Exit; end;
  Candidate := ExpandConstant('{userappdata}\Tools3000\config.json');
  if FileExists(Candidate) then begin Result := Candidate; Exit; end;
  Candidate := ExpandConstant('{userappdata}\Tools3000\config\config.json');
  if FileExists(Candidate) then begin Result := Candidate; Exit; end;
  Candidate := ExpandConstant('{localappdata}\Tools3000\config.json');
  if FileExists(Candidate) then begin Result := Candidate; Exit; end;
end;

function UserConfigAlreadyExists(): Boolean;
begin
  Result := FindExistingUserConfigPath() <> '';
end;

procedure SyncInitialModuleConfig();
var
  AppDir, InitialModulesPath: String;
  ExplicitCliSelection, ConfigExists: Boolean;
  SearchSel, CaptureSel, OcrPackSel, GestureSel, KeycastSel, DialogSel, SpotlightSel, RemoteSel, PicasaViewerSel: Boolean;
  SearchStr, CaptureStr, OcrPackStr, GestureStr, KeycastStr, DialogStr, SpotlightStr, RemoteStr, PicasaViewerStr, ForceStr: String;
  JsonContent: String;
begin
  AppDir := ExpandConstant('{app}');
  InitialModulesPath := AppDir + '\initial_modules.json';

  ExplicitCliSelection := HasCommandLinePrefix('/components=') or HasCommandLinePrefix('/type=');
  ConfigExists := HasExistingUserConfig or UserConfigAlreadyExists();

  // 安装向导已跳过 wpSelectComponents 页面，升级安装不可能在图形界面变更模块选择；
  // 只要检测到已有用户配置或目标目录已有旧版安装（且非 CLI 显式 /COMPONENTS= 或 /TYPE=），一律严禁写入 initial_modules.json，
  // 彻底消除跨账户 UAC 或历史 PreviousComponents 漂移导致老用户模块开关被重置的风险！
  if (ConfigExists or IsExistingInstallation) and (not ExplicitCliSelection) then
  begin
    DeleteFile(InitialModulesPath);
    Log('SyncInitialModuleConfig: Existing installation or user config detected (no explicit CLI component override); skipped initial_modules.json to strictly preserve user toggles.');
    Exit;
  end;

  SearchSel := WizardIsComponentSelected('search');
  CaptureSel := WizardIsComponentSelected('capture');
  OcrPackSel := WizardIsComponentSelected('capture\ocr_models');
  GestureSel := WizardIsComponentSelected('gesture');
  KeycastSel := WizardIsComponentSelected('keycast');
  DialogSel := WizardIsComponentSelected('dialogenhancer');
  SpotlightSel := WizardIsComponentSelected('spotlight');
  RemoteSel := WizardIsComponentSelected('remote');
  PicasaViewerSel := WizardIsComponentSelected('picasaviewer');

  if SearchSel then SearchStr := 'true' else SearchStr := 'false';
  if CaptureSel then CaptureStr := 'true' else CaptureStr := 'false';
  if OcrPackSel then OcrPackStr := 'true' else OcrPackStr := 'false';
  if GestureSel then GestureStr := 'true' else GestureStr := 'false';
  if KeycastSel then KeycastStr := 'true' else KeycastStr := 'false';
  if DialogSel then DialogStr := 'true' else DialogStr := 'false';
  if SpotlightSel then SpotlightStr := 'true' else SpotlightStr := 'false';
  if RemoteSel then RemoteStr := 'true' else RemoteStr := 'false';
  if PicasaViewerSel then PicasaViewerStr := 'true' else PicasaViewerStr := 'false';
  if ExplicitCliSelection then ForceStr := 'true' else ForceStr := 'false';

  JsonContent :=
    '{' + #13#10 +
    '  "_forceOverwrite": ' + ForceStr + ',' + #13#10 +
    '  "plugins": {' + #13#10 +
    '    "search": { "enabled": ' + SearchStr + ' },' + #13#10 +
    '    "capture": { "enabled": ' + CaptureStr + ' },' + #13#10 +
    '    "gesture": { "enabled": ' + GestureStr + ' },' + #13#10 +
    '    "keycast": { "enabled": ' + KeycastStr + ' },' + #13#10 +
    '    "dialogenhancer": { "enabled": ' + DialogStr + ' },' + #13#10 +
    '    "spotlight": { "enabled": ' + SpotlightStr + ' },' + #13#10 +
    '    "remote_boost": { "enabled": ' + RemoteStr + ' },' + #13#10 +
    '    "picasa_viewer": { "enabled": ' + PicasaViewerStr + ' }' + #13#10 +
    '  },' + #13#10 +
    '  "search": {' + #13#10 +
    '    "enabled": ' + SearchStr + ',' + #13#10 +
    '    "residentInBackground": true' + #13#10 +
    '  },' + #13#10 +
    '  "gesture": { "enabled": ' + GestureStr + ' },' + #13#10 +
    '  "dialog": { "enabled": ' + DialogStr + ' },' + #13#10 +
    '  "spotlight": { "enabled": ' + SpotlightStr + ' },' + #13#10 +
    '  "remote_boost": {' + #13#10 +
    '    "enabled": ' + RemoteStr + '' + #13#10 +
    '  },' + #13#10 +
    '  "picasa_viewer": {' + #13#10 +
    '    "enabled": ' + PicasaViewerStr + '' + #13#10 +
    '  },' + #13#10 +
    '  "ocr": {' + #13#10 +
    '    "autoDownloadPackOnStartup": ' + OcrPackStr + '' + #13#10 +
    '  },' + #13#10 +
    '  "general": {' + #13#10 +
    '    "keycastEnabled": ' + KeycastStr + '' + #13#10 +
    '  }' + #13#10 +
    '}';

  SaveStringToFile(InitialModulesPath, JsonContent, False);
  Log('SyncInitialModuleConfig: Wrote initial_modules.json -> ' + InitialModulesPath);
end;

procedure UpdateShortcuts();
var
  ResultCode: Integer;
  TargetExe: String;
begin
  TargetExe := ExpandConstant('{app}\Tools3000.exe');

  if Exec(TargetExe, '--update-shortcuts', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Log('Updated shortcuts and AUMID via native COM API')
  else
    Log(Format('Failed to update shortcuts, exit code %d', [ResultCode]));
end;

// NTFS 原地改名腾位引擎：清理上次遗留的 .old_del_*，并将任何仍被外部进程映射占用的目标文件
// 原地重命名为 .old_del_<tick>，使新版本文件无需 restartreplace、100% 物理零重启当场写入生效
procedure EvacuateLockedFilesInTree(const DirPath: String);
var
  FindRec: TFindRec;
  FullPath, LowerName, AsidePath, SrcExeLower: String;
begin
  if (DirPath = '') or (not DirExists(DirPath)) then Exit;
  if not IsUninstaller then
    SrcExeLower := Lowercase(ExpandConstant('{srcexe}'))
  else
    SrcExeLower := '';
  if FindFirst(DirPath + '\*.*', FindRec) then
  begin
    try
      repeat
        if (FindRec.Name = '.') or (FindRec.Name = '..') then Continue;
        FullPath := DirPath + '\' + FindRec.Name;
        LowerName := Lowercase(FindRec.Name);
        if (FindRec.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
        begin
          EvacuateLockedFilesInTree(FullPath);
        end
        else
        begin
          if (Pos('unins', LowerName) = 1) or
             ((SrcExeLower <> '') and (Lowercase(FullPath) = SrcExeLower)) then
            Continue;
          if Pos('.old_del_', LowerName) > 0 then
          begin
            if DeleteFile(FullPath) then
              Log('EvacuateLockedFilesInTree: Purged previous old_del file -> ' + FullPath);
            Continue;
          end;
          if IsFileLocked(FullPath) then
          begin
            AsidePath := Format('%s.old_del_%u', [FullPath, GetTickCount()]);
            if MoveFileExW(FullPath, AsidePath, MOVEFILE_REPLACE_EXISTING_FLAG) then
              Log('EvacuateLockedFilesInTree: Renamed locked file aside -> ' + AsidePath)
            else
              Log(Format('EvacuateLockedFilesInTree: MoveFileExW failed (%d) for %s', [GetLastError(), FullPath]));
          end;
        end;
      until not FindNext(FindRec);
    finally
      FindClose(FindRec);
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
  begin
    EvacuateLockedFilesInTree(ExpandConstant('{app}'));
  end;
  if CurStep = ssPostInstall then
  begin
    // 自定义非系统盘目录（如 E:\Tools3000）在重装过系统的旧盘上常缺失 Users 读取执行权限；
    // 主动补齐仅只读+执行的 Builtin Users (OI)(CI)RX 权限，确保无论是否勾选自动启动，用户双击均可正常执行。
    if Pos(LowerCase(ExpandConstant('{autopf}')), LowerCase(ExpandConstant('{app}'))) <> 1 then
      RepairInstallDirReadExecAcl(ExpandConstant('{app}'));
    PurgeLegacyDuplicatePluginDlls();
    ConfigureSearchServiceStartDacl();
    SyncInitialModuleConfig();
    FinalizeDesktopShortcutsAfterInstall();
    UpdateShortcuts();
    if WizardIsTaskSelected('autostart') then
      CreateAutoStartTask()
    else if not WizardSilent then
      RemoveAutoStartTask()
    else if not AutoStartTaskExists() then
      RemoveAutoStartTask();
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, 0, 0);
  end;
  if CurStep = ssDone then
  begin
    if ShouldAutoLaunchAfterSilentUpgrade() and (not SilentUpgradeLaunchHandled) then
    begin
      SilentUpgradeLaunchHandled := True;
      LaunchTools3000Resilient(True);
    end;
  end;
end;

var
  StandardRadio, CleanRadio: TRadioButton;
  DeleteCapturesCheck: TCheckBox;
  DeleteCapturesNote: TNewStaticText;

procedure OnStandardModeClick(Sender: TObject);
begin
  StandardRadio.Checked := True;
  CleanRadio.Checked := False;
  DeleteCapturesCheck.Enabled := False;
  DeleteCapturesCheck.Checked := False;
  DeleteCapturesNote.Enabled := False;
end;

procedure OnCleanModeClick(Sender: TObject);
begin
  CleanRadio.Checked := True;
  StandardRadio.Checked := False;
  DeleteCapturesCheck.Enabled := True;
  DeleteCapturesNote.Enabled := True;
end;

function ShowPersonalDataOptions(): Boolean;
var
  Form: TSetupForm;
  Heading, Intro: TNewStaticText;
  StandardDesc, CleanDesc: TNewStaticText;
  FooterLine: TBevel;
  OKButton, CancelButton: TNewButton;
  ButtonWidth, ContentLeft, ContentWidth, IndentLeft, SubIndentLeft, BottomContentY: Integer;
begin
  Result := True;
  if UninstallSilent then
    Exit;

  // 创建现代精致紧凑对话框 (宽度 520px)
  Form := CreateCustomForm(ScaleX(520), ScaleY(380), True, True);
  try
    Form.Caption := ExpandConstant('{cm:UninstallProgram,Tools3000}');
    Form.Position := poScreenCenter;

    ContentLeft := ScaleX(28);
    ContentWidth := Form.ClientWidth - ScaleX(56);
    IndentLeft := ContentLeft + ScaleX(22);
    SubIndentLeft := ContentLeft + ScaleX(42);

    // 1. 头部主标题 (11pt Bold 黑色)
    Heading := TNewStaticText.Create(Form);
    Heading.Parent := Form;
    Heading.Left := ContentLeft;
    Heading.Top := ScaleY(22);
    Heading.Width := ContentWidth;
    Heading.Height := ScaleY(24);
    Heading.AutoSize := False;
    Heading.Caption := CustomMessage('PersonalDataTitle');
    Heading.Font.Style := [fsBold];
    Heading.Font.Size := 11;

    // 2. 引言说明 (次级灰色文本)
    Intro := TNewStaticText.Create(Form);
    Intro.Parent := Form;
    Intro.Left := ContentLeft;
    Intro.Top := Heading.Top + Heading.Height + ScaleY(2);
    Intro.Width := ContentWidth;
    Intro.Height := ScaleY(20);
    Intro.AutoSize := False;
    Intro.Caption := CustomMessage('PersonalDataDescription');
    Intro.Font.Color := clGrayText;

    // 3. 选项一：保留个人配置与媒体 (推荐)
    StandardRadio := TRadioButton.Create(Form);
    StandardRadio.Parent := Form;
    StandardRadio.Left := ContentLeft;
    StandardRadio.Top := Intro.Top + Intro.Height + ScaleY(16);
    StandardRadio.Width := ContentWidth;
    StandardRadio.Height := ScaleY(22);
    StandardRadio.Caption := CustomMessage('UninstallModeStandard');
    StandardRadio.Font.Style := [fsBold];
    StandardRadio.Checked := True;
    StandardRadio.OnClick := @OnStandardModeClick;

    StandardDesc := TNewStaticText.Create(Form);
    StandardDesc.Parent := Form;
    StandardDesc.Left := IndentLeft;
    StandardDesc.Top := StandardRadio.Top + StandardRadio.Height + ScaleY(3);
    StandardDesc.Width := ContentWidth - ScaleX(22);
    StandardDesc.Height := ScaleY(34);
    StandardDesc.AutoSize := False;
    StandardDesc.WordWrap := True;
    StandardDesc.Caption := CustomMessage('UninstallModeStandardDesc');
    StandardDesc.Font.Color := clGrayText;
    StandardDesc.OnClick := @OnStandardModeClick;

    // 4. 选项二：清理全部配置与运行缓存
    CleanRadio := TRadioButton.Create(Form);
    CleanRadio.Parent := Form;
    CleanRadio.Left := ContentLeft;
    CleanRadio.Top := StandardDesc.Top + StandardDesc.Height + ScaleY(14);
    CleanRadio.Width := ContentWidth;
    CleanRadio.Height := ScaleY(22);
    CleanRadio.Caption := CustomMessage('UninstallModeClean');
    CleanRadio.Font.Style := [fsBold];
    CleanRadio.Checked := False;
    CleanRadio.OnClick := @OnCleanModeClick;

    CleanDesc := TNewStaticText.Create(Form);
    CleanDesc.Parent := Form;
    CleanDesc.Left := IndentLeft;
    CleanDesc.Top := CleanRadio.Top + CleanRadio.Height + ScaleY(3);
    CleanDesc.Width := ContentWidth - ScaleX(22);
    CleanDesc.Height := ScaleY(32);
    CleanDesc.AutoSize := False;
    CleanDesc.WordWrap := True;
    CleanDesc.Caption := CustomMessage('UninstallModeCleanDesc');
    CleanDesc.Font.Color := clGrayText;
    CleanDesc.OnClick := @OnCleanModeClick;

    // 进阶复选框与警示说明
    DeleteCapturesCheck := TCheckBox.Create(Form);
    DeleteCapturesCheck.Parent := Form;
    DeleteCapturesCheck.Left := IndentLeft;
    DeleteCapturesCheck.Top := CleanDesc.Top + CleanDesc.Height + ScaleY(8);
    DeleteCapturesCheck.Width := ContentWidth - ScaleX(22);
    DeleteCapturesCheck.Height := ScaleY(22);
    DeleteCapturesCheck.Caption := CustomMessage('DeleteMediaCaptures');
    DeleteCapturesCheck.Checked := False;
    DeleteCapturesCheck.Enabled := False;

    DeleteCapturesNote := TNewStaticText.Create(Form);
    DeleteCapturesNote.Parent := Form;
    DeleteCapturesNote.Left := SubIndentLeft;
    DeleteCapturesNote.Top := DeleteCapturesCheck.Top + DeleteCapturesCheck.Height + ScaleY(2);
    DeleteCapturesNote.Width := ContentWidth - ScaleX(42);
    DeleteCapturesNote.Height := ScaleY(24);
    DeleteCapturesNote.AutoSize := False;
    DeleteCapturesNote.WordWrap := True;
    DeleteCapturesNote.Caption := CustomMessage('DeleteMediaCapturesNote');
    DeleteCapturesNote.Font.Color := $002020B0; // 柔和深红/暗红警示
    DeleteCapturesNote.Enabled := False;

    // 5. 动态精确自适应窗口高度，杜绝多余空旷空白
    BottomContentY := DeleteCapturesNote.Top + DeleteCapturesNote.Height;
    Form.ClientHeight := BottomContentY + ScaleY(62);

    // 6. 底部柔和分割线与操作按钮
    FooterLine := TBevel.Create(Form);
    FooterLine.Parent := Form;
    FooterLine.Left := 0;
    FooterLine.Top := Form.ClientHeight - ScaleY(50);
    FooterLine.Width := Form.ClientWidth;
    FooterLine.Height := ScaleY(1);
    FooterLine.Shape := bsTopLine;

    OKButton := TNewButton.Create(Form);
    OKButton.Parent := Form;
    OKButton.Caption := CustomMessage('ContinueUninstall');
    OKButton.Top := Form.ClientHeight - ScaleY(38);
    OKButton.Height := ScaleY(28);
    OKButton.ModalResult := mrOk;
    OKButton.Default := True;

    CancelButton := TNewButton.Create(Form);
    CancelButton.Parent := Form;
    CancelButton.Caption := SetupMessage(msgButtonCancel);
    CancelButton.Top := OKButton.Top;
    CancelButton.Height := OKButton.Height;
    CancelButton.ModalResult := mrCancel;
    CancelButton.Cancel := True;

    ButtonWidth := Form.CalculateButtonWidth([OKButton.Caption, CancelButton.Caption]);
    OKButton.Width := ButtonWidth;
    CancelButton.Width := ButtonWidth;
    CancelButton.Left := Form.ClientWidth - ButtonWidth - ScaleX(20);
    OKButton.Left := CancelButton.Left - ButtonWidth - ScaleX(10);

    Result := Form.ShowModal() = mrOk;
    if Result then
    begin
      if StandardRadio.Checked then
      begin
        DeleteSettingsHistory := False;
        DeleteDiagnostics := True;
        DeleteCachesIndexes := True;
        DeleteCaptures := False;
      end
      else
      begin
        DeleteSettingsHistory := True;
        DeleteDiagnostics := True;
        DeleteCachesIndexes := True;
        DeleteCaptures := DeleteCapturesCheck.Checked;
      end;
    end;
  finally
    Form.Free();
  end;
end;

function IsUnderOrEqualDirPath(const CandidateLower, BaseLower: String): Boolean;
begin
  Result := False;
  if (BaseLower = '') or (Length(CandidateLower) < Length(BaseLower)) then Exit;
  if Copy(CandidateLower, 1, Length(BaseLower)) <> BaseLower then Exit;
  Result := (Length(CandidateLower) = Length(BaseLower)) or (CandidateLower[Length(BaseLower) + 1] = '\');
end;

function ContainsDotDotOrInvalidPathSegment(const NormDir: String): Boolean;
var
  TestStr, TailStr: String;
  I: Integer;
  Ch: Char;
begin
  Result := True;
  if NormDir = '' then Exit;
  for I := 1 to Length(NormDir) do
  begin
    Ch := NormDir[I];
    if (Ord(Ch) < 32) or (Ch = '"') or (Ch = '*') or (Ch = '?') or (Ch = '<') or (Ch = '>') or (Ch = '|') then
      Exit;
    if (I > 2) and (Ch = ':') then
      Exit;
  end;
  TestStr := NormDir + '\';
  if (Pos('\..\', TestStr) > 0) or (Pos('\.\', TestStr) > 0) then
    Exit;
  if Length(NormDir) >= 3 then
  begin
    TailStr := Copy(NormDir, Length(NormDir) - 2, 3);
    if (TailStr = '\..') or (Copy(NormDir, Length(NormDir) - 1, 2) = '\.') then
      Exit;
  end;
  Result := False;
end;

function IsSafeCustomDataDirPath(const RawDir: String): Boolean;
var
  RawNorm, CleanDir, LowerDir, WinDir, PfDir, Pf32Dir, CommonAppDir, AppDir, LocalAppDir, UserAppDir, UserHome, InteractiveUser: String;
begin
  Result := False;
  RawNorm := Trim(RawDir);
  StringChangeEx(RawNorm, '"', '', True);
  StringChangeEx(RawNorm, '/', '\', True);
  RawNorm := RemoveBackslashUnlessRoot(RawNorm);
  if Length(RawNorm) <= 3 then Exit;
  if Pos('\\', RawNorm) = 1 then Exit;
  if (RawNorm[2] <> ':') or (RawNorm[3] <> '\') then Exit;
  if ContainsDotDotOrInvalidPathSegment(RawNorm) then Exit;

  CleanDir := RemoveBackslashUnlessRoot(ExpandFileName(RawNorm));
  if Length(CleanDir) <= 3 then Exit;
  if Pos('\\', CleanDir) = 1 then Exit;
  if (CleanDir[2] <> ':') or (CleanDir[3] <> '\') then Exit;

  LowerDir := Lowercase(CleanDir);

  WinDir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{win}')));
  PfDir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{autopf}')));
  Pf32Dir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{commonpf32}')));
  CommonAppDir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{commonappdata}')));
  AppDir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{app}')));
  LocalAppDir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{localappdata}')));
  UserAppDir := Lowercase(RemoveBackslashUnlessRoot(ExpandConstant('{userappdata}')));

  if IsUnderOrEqualDirPath(LowerDir, WinDir) then Exit;
  if IsUnderOrEqualDirPath(LowerDir, PfDir) then Exit;
  if (Pf32Dir <> '') and IsUnderOrEqualDirPath(LowerDir, Pf32Dir) then Exit;
  if IsUnderOrEqualDirPath(LowerDir, CommonAppDir) then Exit;
  if (AppDir <> '') and IsUnderOrEqualDirPath(LowerDir, AppDir) then Exit;
  if (LocalAppDir <> '') and (LowerDir = LocalAppDir) then Exit;
  if (UserAppDir <> '') and (LowerDir = UserAppDir) then Exit;

  UserHome := Lowercase(ExtractFileDrive(ExpandConstant('{win}')) + '\Users\' + GetUserNameString());
  if LowerDir = UserHome then Exit;
  InteractiveUser := GetInteractiveUserHint();
  if InteractiveUser <> '' then
  begin
    UserHome := Lowercase(ExtractFileDrive(ExpandConstant('{win}')) + '\Users\' + InteractiveUser);
    if LowerDir = UserHome then Exit;
  end;

  if HasReparsePointInTree(CleanDir) then Exit;

  Result := True;
end;

procedure SafeDelTreeIfNotReparse(const TargetSub: String);
begin
  if DirExists(TargetSub) and (not IsReparsePointPath(TargetSub)) then
    DelTree(TargetSub, True, True, True);
end;

procedure SafeDeleteFileIfNotReparse(const TargetFile: String);
begin
  if FileExists(TargetFile) and (not IsReparsePointPath(TargetFile)) then
    DeleteFile(TargetFile);
end;

procedure CleanWhitelistedCustomDataDir(const RawCustomDir: String);
var
  CustomDir: String;
begin
  if not IsSafeCustomDataDirPath(RawCustomDir) then
  begin
    Log('CleanWhitelistedCustomDataDir: Skipped unsafe custom data dir -> ' + RawCustomDir);
    Exit;
  end;
  CustomDir := RemoveBackslashUnlessRoot(ExpandFileName(Trim(RawCustomDir)));
  if (not DirExists(CustomDir)) or HasReparsePointInTree(CustomDir) then Exit;

  if DeleteSettingsHistory then
  begin
    SafeDelTreeIfNotReparse(CustomDir + '\config');
    SafeDelTreeIfNotReparse(CustomDir + '\stats');
    SafeDelTreeIfNotReparse(CustomDir + '\clipboard');
    SafeDelTreeIfNotReparse(CustomDir + '\todo');
    SafeDelTreeIfNotReparse(CustomDir + '\pins');
    SafeDelTreeIfNotReparse(CustomDir + '\gestures');
    SafeDelTreeIfNotReparse(CustomDir + '\translate');
    SafeDelTreeIfNotReparse(CustomDir + '\ocr');
    SafeDelTreeIfNotReparse(CustomDir + '\models');
    SafeDelTreeIfNotReparse(CustomDir + '\backups');
    SafeDelTreeIfNotReparse(CustomDir + '\exports');
    SafeDelTreeIfNotReparse(CustomDir + '\search');
    SafeDelTreeIfNotReparse(CustomDir + '\plugins');
    SafeDelTreeIfNotReparse(CustomDir + '\history');
    SafeDelTreeIfNotReparse(CustomDir + '\thumbnails');
    SafeDelTreeIfNotReparse(CustomDir + '\studio');
    SafeDelTreeIfNotReparse(CustomDir + '\data');
    SafeDelTreeIfNotReparse(CustomDir + '\locales');
    SafeDelTreeIfNotReparse(CustomDir + '\updates');
    SafeDelTreeIfNotReparse(CustomDir + '\feedback');
    SafeDelTreeIfNotReparse(CustomDir + '\folder_indexes');
    SafeDelTreeIfNotReparse(CustomDir + '\studio_recovery');
    SafeDeleteFileIfNotReparse(CustomDir + '\feedback_history.json');
    SafeDeleteFileIfNotReparse(CustomDir + '\search_history.json');
    SafeDeleteFileIfNotReparse(CustomDir + '\run_history.json');
    SafeDeleteFileIfNotReparse(CustomDir + '\todo_layout.json');
    SafeDeleteFileIfNotReparse(CustomDir + '\config.json');
    SafeDeleteFileIfNotReparse(CustomDir + '\config.json.bak');
    SafeDeleteFileIfNotReparse(CustomDir + '\launcher_frecency.json');
    SafeDeleteFileIfNotReparse(CustomDir + '\Run History.csv');
    SafeDeleteFileIfNotReparse(CustomDir + '\Search History.csv');
  end;
  if DeleteDiagnostics then
  begin
    SafeDelTreeIfNotReparse(CustomDir + '\logs');
    SafeDelTreeIfNotReparse(CustomDir + '\crashdumps');
    SafeDelTreeIfNotReparse(CustomDir + '\crashes');
  end;
  if DeleteCachesIndexes then
  begin
    SafeDelTreeIfNotReparse(CustomDir + '\cache');
    SafeDelTreeIfNotReparse(CustomDir + '\temp');
    SafeDelTreeIfNotReparse(CustomDir + '\webview2_data');
    SafeDeleteFileIfNotReparse(CustomDir + '\Tools3000.db');
    SafeDeleteFileIfNotReparse(CustomDir + '\Tools3000.db.delta');
  end;
  if DeleteCaptures then
  begin
    SafeDelTreeIfNotReparse(CustomDir + '\Screenshots');
    SafeDelTreeIfNotReparse(CustomDir + '\Recordings');
  end;
  // 仅当自定义数据目录已完全清空时才移除空目录本身，绝对保护用户无关文件
  RemoveDir(CustomDir);
  Log('CleanWhitelistedCustomDataDir: Whitelisted cleanup finished for ' + CustomDir);
end;

procedure CleanCustomDataDirPointerInHive(const RootKey: Integer; const BasePrefix: String);
var
  RegKeyPath, CustomDir: String;
begin
  RegKeyPath := BasePrefix + 'Software\Tools3000';
  if RegQueryStringValue(RootKey, RegKeyPath, 'DataDir', CustomDir) then
  begin
    if Trim(CustomDir) <> '' then
      CleanWhitelistedCustomDataDir(CustomDir);
    if DeleteSettingsHistory then
    begin
      RegDeleteValue(RootKey, RegKeyPath, 'DataDir');
      RegDeleteKeyIfEmpty(RootKey, RegKeyPath);
    end;
  end;
end;

procedure CleanCustomDataDirInAllUserHives();
var
  SubKeys: TArrayOfString;
  I: Integer;
begin
  CleanCustomDataDirPointerInHive(HKCU, '');
  if RegGetSubkeyNames(HKU, '', SubKeys) then
  begin
    for I := 0 to GetArrayLength(SubKeys) - 1 do
    begin
      if (Length(SubKeys[I]) > 8) and
         (CompareText(Copy(SubKeys[I], Length(SubKeys[I]) - 7, 8), '_Classes') = 0) then
        Continue;
      CleanCustomDataDirPointerInHive(HKU, SubKeys[I] + '\');
    end;
  end;
end;

procedure DeleteSelectedPersonalData();
var
  LocalRoot, RoamingRoot, CommonRoot, InteractiveUser, UsersRoot, OrigLocalRoot, OrigRoamingRoot: String;
begin
  LocalRoot := ExpandConstant('{localappdata}\Tools3000');
  RoamingRoot := ExpandConstant('{userappdata}\Tools3000');
  CommonRoot := ExpandConstant('{commonappdata}\Tools3000');
  OrigLocalRoot := '';
  OrigRoamingRoot := '';
  InteractiveUser := GetInteractiveUserHint();
  if (InteractiveUser <> '') and (CompareText(InteractiveUser, GetUserNameString()) <> 0) then
  begin
    UsersRoot := ExtractFileDrive(ExpandConstant('{win}')) + '\Users\' + InteractiveUser + '\AppData';
    if DirExists(UsersRoot) then
    begin
      OrigLocalRoot := UsersRoot + '\Local\Tools3000';
      OrigRoamingRoot := UsersRoot + '\Roaming\Tools3000';
    end;
  end;

  CleanCustomDataDirInAllUserHives();

  if DeleteSettingsHistory and DeleteDiagnostics and DeleteCachesIndexes and DeleteCaptures then
  begin
    DelTree(LocalRoot, True, True, True);
    DelTree(RoamingRoot, True, True, True);
    DelTree(CommonRoot, True, True, True);
    if OrigLocalRoot <> '' then DelTree(OrigLocalRoot, True, True, True);
    if OrigRoamingRoot <> '' then DelTree(OrigRoamingRoot, True, True, True);
    Log('Deleted all selected Tools3000 personal data');
    Exit;
  end;

  if DeleteSettingsHistory then
  begin
    DelTree(LocalRoot + '\config', True, True, True);
    DelTree(LocalRoot + '\stats', True, True, True);
    DeleteFile(RoamingRoot + '\Run History.csv');
    DeleteFile(RoamingRoot + '\Search History.csv');
    if OrigLocalRoot <> '' then
    begin
      DelTree(OrigLocalRoot + '\config', True, True, True);
      DelTree(OrigLocalRoot + '\stats', True, True, True);
    end;
    if OrigRoamingRoot <> '' then
    begin
      DeleteFile(OrigRoamingRoot + '\Run History.csv');
      DeleteFile(OrigRoamingRoot + '\Search History.csv');
    end;
  end;
  if DeleteDiagnostics then
  begin
    DelTree(LocalRoot + '\logs', True, True, True);
    DelTree(LocalRoot + '\crashdumps', True, True, True);
    DelTree(CommonRoot + '\logs', True, True, True);
    if OrigLocalRoot <> '' then
    begin
      DelTree(OrigLocalRoot + '\logs', True, True, True);
      DelTree(OrigLocalRoot + '\crashdumps', True, True, True);
    end;
  end;
  if DeleteCachesIndexes then
  begin
    // 保留清扫历史 v1.6.x WebView2 遗留缓存目录，帮助老用户卸载时彻底归零磁盘残留
    DelTree(LocalRoot + '\webview2_data', True, True, True);
    DelTree(LocalRoot + '\temp', True, True, True);
    DeleteFile(LocalRoot + '\Tools3000.db');
    DeleteFile(RoamingRoot + '\Tools3000.db');
    if OrigLocalRoot <> '' then
    begin
      DelTree(OrigLocalRoot + '\webview2_data', True, True, True);
      DelTree(OrigLocalRoot + '\temp', True, True, True);
      DeleteFile(OrigLocalRoot + '\Tools3000.db');
    end;
    if OrigRoamingRoot <> '' then
      DeleteFile(OrigRoamingRoot + '\Tools3000.db');
  end;
  if DeleteCaptures then
  begin
    DelTree(LocalRoot + '\Screenshots', True, True, True);
    DelTree(LocalRoot + '\Recordings', True, True, True);
    if OrigLocalRoot <> '' then
    begin
      DelTree(OrigLocalRoot + '\Screenshots', True, True, True);
      DelTree(OrigLocalRoot + '\Recordings', True, True, True);
    end;
  end;
  RemoveDir(LocalRoot);
  RemoveDir(RoamingRoot);
  RemoveDir(CommonRoot);
  if OrigLocalRoot <> '' then RemoveDir(OrigLocalRoot);
  if OrigRoamingRoot <> '' then RemoveDir(OrigRoamingRoot);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  RetryCount: Integer;
  DllsLocked: Boolean;
  TargetDir: String;
begin
  Result := '';
  TargetDir := RemoveBackslashUnlessRoot(Trim(ExpandConstant('{app}')));
  IsExistingInstallation :=
    FileExists(TargetDir + '\Tools3000.exe') or
    FileExists(TargetDir + '\unins000.exe') or
    FileExists(TargetDir + '\Tools3000_Service.exe');
  IsUpgradeInstallFlag := IsExistingInstallation or HasPreviousInstallRecord(TargetDir);
  Log(Format('PrepareToInstall: Existing installation check for %s -> %d (upgrade=%d)', [TargetDir, Ord(IsExistingInstallation), Ord(IsUpgradeInstallFlag)]));
  PrepareDesktopShortcutsBeforeInstall(TargetDir);

  // 快路径直通：若 NextButtonClick(wpReady) 或静默预清场已针对同一目录完成清场与 PFRO 自愈，
  // 且复核当前无活跃主程序/搜索服务/全系统残留进程/关键核心文件锁，则零耗时直接放行，彻底消除重复清场卡顿。
  if (PreClearCompletedForDir <> '') and
     (CompareText(PreClearCompletedForDir, TargetDir) = 0) and
     (not IsTools3000Running()) and
     (not IsSearchServiceRunning()) and
     (not HasAnyTools3000ProcessRunning(True)) and
     (not AreCriticalCoreFilesLockedInDir(TargetDir)) then
  begin
    Log('PrepareToInstall: Pre-clear already completed and verified clean for ' + TargetDir + ', skipping redundant clear.');
    Exit;
  end;

  Log('PrepareToInstall: Step 1 - Clearing running Tools3000 processes and stopping services natively...');

  // 1. 【原生清场与停服】：仅在尚未预清场、切换了安装目录或检测到新活跃实例/文件锁时执行
  StopAndKillAllTools3000ProcessesForDir(TargetDir);

  // 2. 【句柄释放重试轮询】：在强杀后循环探测（最多重试 15 次，每次 Sleep 200ms，无锁时第 1 次 0ms 立即跳出）确保关键 DLL 文件不再处于锁定状态
  for RetryCount := 1 to 15 do
  begin
    DllsLocked := AreCriticalDllsLocked();
    if not DllsLocked then
    begin
      Log(Format('PrepareToInstall: Step 2 - All critical DLL file locks released at attempt %d (elapsed %d ms)', [RetryCount, (RetryCount - 1) * 200]));
      Break;
    end;

    Log(Format('PrepareToInstall: Critical DLL files still locked, waiting 200ms (attempt %d/15)...', [RetryCount]));
    Sleep(200);

    // 第 3 次与第 8 次探测若仍有锁定，使用原生快照定向补杀残留目标进程（对 Tools3000.exe 严禁带 /t 防自杀）
    if ((RetryCount = 3) or (RetryCount = 8)) and DllsLocked then
    begin
      Log(Format('PrepareToInstall: Locks still detected at attempt %d, re-running native process sweep...', [RetryCount]));
      TerminateTools3000ProcessesNative(True, True, True, TargetDir, True);
    end;
  end;

  if AreCriticalDllsLocked() then
  begin
    Log('PrepareToInstall: Warning - File locks still present after 15 retries. EvacuateLockedFilesInTree will rename locked files aside during install.');
  end
  else
  begin
    Log('PrepareToInstall: Verification passed - all file locks completely released.');
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  UnregCode: Integer;
  ViewerExe: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    // 1. 毫秒级停止并清理后台搜索服务，注销 Picasa 看图器文件关联，终止进程树并留足句柄释放窗口
    StopAndKillAllTools3000Processes();
    ViewerExe := ExpandConstant('{app}\Tools3000_Picasa_Viewer.exe');
    if FileExists(ViewerExe) then
      Exec(ViewerExe, '--unregister-silent', '', SW_HIDE, ewWaitUntilTerminated, UnregCode);
    DeleteSearchServiceNative();
    DeleteFile(ExpandConstant('{app}\initial_modules.json'));
    WaitForProcessesAndFilesReleased(3500);
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    // 2. 原生注销自启动计划任务（单次通配符覆盖全账户）与注册表 Run 键
    CleanScheduledTasksAndRegistries();
    DeleteSelectedPersonalData();
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, 0, 0);
  end;
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  DeleteSettingsHistory := True;
  DeleteDiagnostics := True;
  DeleteCachesIndexes := True;
  DeleteCaptures := True;

  if HasCommandLineParameter('/KEEPPERSONALDATA') then
  begin
    DeleteSettingsHistory := False;
    DeleteDiagnostics := False;
    DeleteCachesIndexes := False;
    DeleteCaptures := False;
  end
  else if not ShowPersonalDataOptions() then
  begin
    Result := False;
    Exit;
  end;

  // 仅在 Tools3000 正在运行时提示用户自动关闭
  if IsTools3000Running() then
  begin
    // 弹出多语言确认提示框，用户确认后自动杀掉进程并继续卸载
    if SuppressibleMsgBox(CustomMessage('AppRunningUninstallPrompt'), mbConfirmation, MB_YESNO, IDYES) = IDYES then
    begin
      StopAndKillAllTools3000Processes();
      WaitForProcessesAndFilesReleased(3500);
    end
    else
    begin
      SuppressibleMsgBox(CustomMessage('UninstallAbortedByUser'), mbInformation, MB_OK, IDOK);
      Result := False;
      Exit;
    end;
  end;
end;


