# Client guide to receipt settings

Send these requests over the app's authenticated Omikron connection. Omikron
forwards them to the account's Iota.

## Account defaults

Read `SendReadReceipts` and `SendReceivedReceipts` from account sync. Send both
booleans with `ReceiptPolicySet` and apply `ReceiptPolicyChanged` for updates from
other devices. The built-in defaults are read on and receive off.

## Contact overrides

Use the existing `setSetting` method to save a contact override.

```ts
await client.setSetting({
  scope: "contact",
  target: String(contact.UserId),
  name: "privacy.receipts.read",
  payload: "false",
});
```

`contact.UserId` here is the Iota principal handle from the synced contact.
Use `privacy.receipts.received` to set the receive override. Each setting takes
the string `"true"` or `"false"`. To go back to the current account default for
one receipt type, call `deleteSetting` with its scope, target, and name. Each
receipt type has its own synced setting, so editing one leaves the other alone.

Read overrides from account sync's `Settings` collection and refresh on
`SyncedSettingChanged`. Match contact scope, target, and name. Track `SettingId`
for deletion notifications and `VersionNumber` for update order. Show each
contact control as **Use default**, **On**, or **Off**, with the current default
shown beside **Use default**.

## Sending receipts

Resolve each field with `override ?? accountDefault` before sending a
`MessageState` relay. A `read` receipt can go out directly from `sent` when the
message is viewed and read receipts are enabled. A `received` receipt reports
client receipt and has its own switch. Iota checks the corresponding effective
setting again before queueing each outgoing receipt. Policy changes apply to new
relay acceptances. Previously queued receipts remain eligible for delivery.
