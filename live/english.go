package main

import "strings"

// Переводим ответ после разбора протокола. Команды, коды подтверждения,
// контрольные суммы и сами копии должны оставаться неизменными.
var englishText = strings.NewReplacer(
	"Проверка меню завершена. Запись не выполнялась.", "Menu check complete. Nothing was written.",
	"Настройки не изменены. Обновите страницу и проверьте совместимость.", "No changes made. Refresh and check compatibility.",
	"Не удалось подтвердить изменение CMOS. Проверьте состояние меню, не повторяйте запись.", "Could not verify the CMOS change. Check the menu state. Do not retry.",
	"Значение CMOS проверено. Перезагрузите устройство и проверьте меню BIOS.", "CMOS value verified. Restart and check the BIOS menu.",
	"Прямой вход в BIOS недоступен.", "Direct BIOS entry is unavailable.",
	"Не удалось подтвердить вход в BIOS. Перезагрузка отменена.", "Could not verify the firmware setup request. Restart cancelled.",
	"Перезагрузка в BIOS.", "Restarting into BIOS.",
	"Подождите перед повторным входом", "Please wait before signing in again",
	"Дождитесь завершения операции", "Wait for the operation to finish",
	"Вход отклонён", "Sign-in rejected",
	"Вход выполнен", "Signed in",
	"Вы вышли из панели", "Signed out",
	"Сеанс отсутствует или запрос устарел", "Session missing or request expired",
	"Копия недоступна", "Backup unavailable",
	"Не определён единственный USB Live с разделом копий", "Cannot identify a unique Live USB drive with a backup partition",
	"Неверная метка раздела", "Invalid partition marker",
	"USB заменён", "USB drive changed",
	"Недостаточно места или раздел подменён", "Not enough space or partition changed",
	"USB недоступен или менее 40 МиБ свободно", "USB unavailable or less than 40 MiB free",
	"USB Live изменён или нет места", "Live USB changed or out of space",
	"Нет проверенного USB Live", "No verified Live USB drive",
	"раздел копий доступен", "backup partition available",
	"контрольный файл проверен", "test file verified",
	"проверка при выгрузке", "verified on download",

	"Не удалось определить одну микросхему SPI объёмом 16 МиБ с секторами 4 КиБ. Проверьте JEDEC и параметры SPI.", "Could not identify a single 16 MiB SPI chip with 4 KiB sectors. Check the JEDEC ID and SPI configuration.",
	"Ошибка чтения содержимого SPI.", "Failed to read SPI flash contents.",
	"Запись для этой микросхемы SPI не поддерживается.", "Writing to this SPI chip is not supported.",
	"Микросхема занята или требуется проверка защиты записи.", "The chip is busy or its write protection needs to be checked.",
	"Параметры контроллера SPI не соответствуют микросхеме.", "The SPI controller settings do not match the chip.",
	"Не удалось подтвердить параметры микросхемы SPI.", "Could not verify the SPI chip parameters.",
	"По таблице SFDP не удалось подтвердить совместимость для записи.", "The SFDP table could not confirm write compatibility.",
	"Доступно только сохранение копии BIOS.", "Only BIOS backup is available.",
	"Требуется Intel N100", "Intel N100 required",
	"сверка дескриптора при чтении SPI", "descriptor checked when SPI is read",
	"Дескриптор SPI отличается от эталона N100. Запись запрещена", "SPI descriptor differs from the N100 reference. Write blocked",
	"Резервная копия не требует чтения маски SATA", "Backup does not require the SATA port mask",
	"разрешение записи запрашивается после подтверждения", "write enable requested only after confirmation",
	"единственный SPI", "unique SPI controller",
	"найдено", "found",
	"SATA при загрузке (журнал драйвера AHCI)", "SATA at boot (AHCI log)",
	"маска", "mask",
	"доступен только порт 0", "only port 0 available",
	"доступны порты 0 и 1", "ports 0 and 1 available",
	"Маска SATA в журнале загрузки не подтверждена.", "SATA port mask unavailable in boot log.",
	"AHCI PI недоступна", "AHCI PI unavailable",
	"чтение AHCI BAR5 через nsr-io", "reading AHCI BAR5 via nsr-io",
	"реализован порт 0", "port 0 implemented",
	"реализованы порты 0 и 1", "ports 0 and 1 implemented",
	"недостоверное значение", "invalid value",
	"вне профиля", "unsupported",
	"Оба порта реализованы. Запись запрещена", "Both ports implemented. Write blocked",
	"Не подтверждено обнаружение SATA-дисков драйвером AHCI", "Cannot verify SATA drive detection by the AHCI driver",
	"Меню BIOS", "BIOS menu",
	"запись заблокирована, ядро 6.12.115 не допущено.", "write blocked for kernel 6.12.115.",
	"RTC NVMEM не подтверждён. Запись запрещена.", "RTC NVMEM unverified. Write blocked.",
	"проверка без чтения ячейки. Запись и возврат запрещены.", "check only, cell not read. Write and restore blocked.",
	"Нет cmos_nvram0 на шине NVMEM.", "No cmos_nvram0 on NVMEM bus.",
	"Обнаружен cmos_nvram0.", "Found cmos_nvram0.",
	"размер", "size",
	"только чтение", "read only",
	"FADT без исключений", "FADT without exclusions",
	"Поставщик или таблица RTC не подтверждены", "RTC provider or table unverified",
	"Запись CMOS в этой сборке отключена. Доступ к 0x6F не доказан.", "CMOS writes are disabled in this build. Access to 0x6F unverified.",
	"Не обычный файл / invalid node", "Invalid node",
	"Подмена монтирования / nested sysfs mount", "Nested sysfs mount",
	"Некорректная FADT / invalid FADT", "Invalid FADT",
	"Нет единственного cmos_nvram0 / no unique provider", "No unique cmos_nvram0 provider",
	"Не подтверждён rtc_cmos / provider mismatch", "RTC provider mismatch (rtc_cmos)",
	"Не подтверждён rtc_cmos PNP0B00 / provider mismatch", "RTC provider mismatch (rtc_cmos PNP0B00)",

	"Занято", "Busy",
	"Выключение. Уберите флешку только после остановки.", "Shutting down. Remove the USB drive only after power-off.",
	"Выключение", "Shutting down",
	"USB занят, действие отменено", "USB busy, operation cancelled",
	"Перезагрузка устройства.", "Restarting device.",
	"СТОП / STOP", "STOP",
	"СТОП", "STOP",
	"Результат не подтверждён. Не выключайте и не повторяйте операцию.", "Result unverified. Keep power on and do not retry.",
	"Результат неизвестен, оставьте питание включённым", "Result unknown. Keep power on",
	"Не выключайте и не повторяйте запись.", "Keep power on and do not retry the write.",
	"Автоматического повтора и перезагрузки нет.", "No automatic retry or restart.",
	"Время истекло.", "Timed out.",
	"Отменено до записи.", "Cancelled before writing.",
	"Копия сохранена.", "Backup saved.",
	"Для новой попытки выберите действие заново.", "Select the action again to retry.",
	"Ожидается отдельное подтверждение", "Awaiting confirmation",
	"Нужен эталон A, 4096 байт", "Reference A required, 4096 bytes",
	"Ошибка RAM", "RAM error",
	"Модель .nsr на USB", "Simulation .nsr on USB",
	"Модель .nsr не сохранена", "Simulation .nsr not saved",
	"МОДЕЛЬ OK", "SIMULATION OK",
	"Команда отклонена", "Command rejected",
	"команда недоступна", "command unavailable",
	"Ошибка запуска", "Failed to start",

	"Требуется холодный запуск", "Cold start required",
	"История и состояние портов не разрешают эту операцию", "Operation blocked by history and port status",
	"Неопределённый результат или повреждённая история Live. Повтор запрещён", "Unknown result or damaged Live history. Do not retry",
	"История изменена", "History changed",
	"Введите точно / Confirm: ", "Confirm: ",
	"Нет подтверждения / cancelled", "Not confirmed, cancelled",
	"несовпадение сборки", "build mismatch",
	"Внимание! Обнаружены SATA-диски. После перезапуска доступность второго порта может измениться.", "Warning! SATA drives detected. The second port's availability may change after restart.",
	"Сброс CMOS не отменит запись. При сбое может потребоваться программатор.", "A CMOS reset cannot undo this write. A failure may require an external programmer.",
	"Изменён каталог", "Directory changed",
	"Изменились условия стенда", "Hardware or test conditions changed",
	"Неполное чтение", "Incomplete read",
	"Имя файла / invalid name", "Invalid file name",
	"Уже исправлено / already fixed", "Already repaired",
	"Уже исправлено", "Already repaired",
	"Нет успешной операции / missing record", "No successful operation recorded",
	"Другая копия или требуется холодный запуск / previous backup or boot", "Different backup or cold start required",
	"Подмена журнала / journal changed", "Journal changed",
	"Маршрут изменён", "Operation sequence changed",
	"Копия проверена / verified", "Backup verified",
	"Требуется / need", "Required",
	"Изменение до записи / changed", "Data changed before writing",
	"Не выключайте и не перезагружайте до OK / ", "",
	"Несовпадение / mismatch", "Mismatch",
	"Операция / operation", "Operation",
	"Сверка / verify", "Verification",
	"вне сектора без изменений / tail unchanged", "unchanged outside the sector",
	"Журнал / journal", "Journal",
	"Не выключайте, не перезагружайте и не повторяйте запись / keep powered, no retry", "Keep power on. Do not restart or retry the write",
	"журнал сохранён / journal saved", "journal saved",
	"Проверка пройдена. Выключите устройство и отключите питание на минуту. Для проверки портов снова загрузитесь с флешки.", "Verified. Shut down the device, disconnect power for 60 seconds, then boot from USB to check the ports.",
	"Штатно выключите систему, отключите питание на минуту, затем повторите probe / ", "",
	"Нужен дескриптор A / expected A, 4096 bytes, SHA-256", "Expected descriptor A, 4096 bytes, SHA-256",
	"ИМИТАЦИЯ / DUMMY", "SIMULATION",
	" · ", " | ",
	" • ", " | ",
)

func english(s string) string {
	s = englishText.Replace(s)
	// В неизвестном сообщении сохраняем коды ошибок, контрольные суммы
	// и служебные строки даже при отсутствии нужных букв в шрифте.
	if strings.IndexFunc(s, func(r rune) bool { return r > 127 }) < 0 {
		return s
	}
	var out strings.Builder
	missing := false
	for _, r := range s {
		if r > 127 {
			if !missing {
				out.WriteString("[see web panel]")
			}
			missing = true
		} else if !missing || r != ' ' {
			missing = false
			out.WriteRune(r)
		}
	}
	return out.String()
}
