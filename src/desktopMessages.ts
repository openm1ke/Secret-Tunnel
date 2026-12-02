import { t } from "./i18n";

export const messageText: Record<string, string> = {
  get "Tunnel startup requested"() { return t("Запускаем туннель…"); },
  get "Tunnel stop requested"() { return t("Останавливаем туннель…"); },
  get "Tunnel restart requested"() { return t("Перезапускаем туннель…"); },
  get "TCP and SSH key authentication OK"() { return t("SSH и ключ: OK."); },
};
