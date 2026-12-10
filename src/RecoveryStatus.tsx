import { t } from "./i18n";

export type WindowsRecoveryStatus = {
  cause: "resume" | "route_changed";
  stage: "waiting_ssh" | "checking" | "confirmed" | "udp_unconfirmed" | "unconfirmed";
};

export default function RecoveryStatus({ recovery }: { recovery?: WindowsRecoveryStatus | null }) {
  if (!recovery) return null;

  const cause = recovery.cause === "resume" ? t("После пробуждения") : t("После смены сетевого маршрута");
  const message = {
    waiting_ssh: t("Ожидаем SSH."),
    checking: t("SSH доступен. Проверяем передачу через SOCKS."),
    confirmed: t("Проверка передачи через SOCKS прошла."),
    udp_unconfirmed: t("TCP и DNS работают, отдельная UDP-проба не подтверждена."),
    unconfirmed: t("Передача через SOCKS пока не подтверждена."),
  }[recovery.stage];

  return <p className={recovery.stage === "unconfirmed" ? "connectionError" : "fieldNote"} role="status">
    <strong>{cause}</strong> · {message}
  </p>;
}
