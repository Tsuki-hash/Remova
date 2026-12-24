/** Only these categories can leave the local diagnostic view. Never echo a native error. */
export function reportReason(message: string) {
  if (!message) return "";
  if (/PATH scope unreadable|cleanup object no longer matches the scan|backup source could not be verified|orphan ownership could not be verified/i.test(message)) return "unverified";
  if (/personal data check incomplete|protected scope changed|personal:changed/i.test(message)) return "unverified";
  if (/personal data|user[ _]data|user[ _]library|sync[ _]conflict|personal:review|用户资料|用户数据/i.test(message)) return "personal_data";
  if (/another installation|shared|service data directory/i.test(message)) return "shared";
  if (/ignored|已忽略|忽略列表/i.test(message)) return "ignored";
  if (/protected path|safety gate|not associated/i.test(message)) return "protected";
  if (/os error (32|33)\b|sharing violation|being used by another process|另一个进程|另一进程/i.test(message)) return "busy";
  if (/read.only attribute|readonly attribute|只读属性/i.test(message)) return "read_only";
  if (/os error 5\b|access is denied|permission denied|拒绝访问/i.test(message)) return "access_denied";
  if (/path missing|os error (2|3)\b|not found in path/i.test(message)) return "missing";
  if (/reboot|restart required/i.test(message)) return "reboot";
  if (/backup|named data stream/i.test(message)) return "backup";
  if (/cancel/i.test(message)) return "cancelled";
  if (/history/i.test(message)) return "history";
  if (message === "ok" || message === "skipped" || message === "deleted") return message;
  return "unknown";
}

export function withholdLocation(message: string) {
  return ["personal_data", "unverified", "ignored"].includes(reportReason(message));
}
