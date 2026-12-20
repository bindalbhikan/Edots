import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../ui/components.dart';
import 'client.dart';
import 'models.dart';
import 'providers.dart';
import 'widgets.dart';

/// Opens a sign-in page in the browser outside the app (overridden in tests).
final edotsOpenUrlProvider = Provider<Future<bool> Function(Uri url)>(
  (ref) =>
      (url) => launchUrl(url, mode: LaunchMode.externalApplication),
);

/// The Google services the owner can pick, in the order shown.
const googleServiceLabels = {
  'gmail': 'Gmail',
  'drive': 'Drive',
  'calendar': 'Calendar',
  'docs': 'Docs',
  'meet': 'Meet',
};

/// The directory's groups in order, each with its kinds in order.
const connectorDirectory = <(String, List<String>)>[
  (
    'Seller portals',
    ['amazon', 'myntra', 'ajio', 'flipkart', 'meesho', 'nykaa', 'shopify'],
  ),
  ('Google', ['google']),
  ('Developer', ['github', 'huggingface']),
  ('Custom MCP server', ['custom']),
];

/// The GitHub secrets a session portal signs in with (`.github/workflows/login-check.yml`).
const portalSecretNames = {
  'ajio': 'AJIO_USERNAME and AJIO_PASSWORD',
  'flipkart': 'FLIPKART_EMAIL and FLIPKART_PASSWORD',
};

IconData connectorIcon(String kind) => switch (kind) {
  'google' => Icons.mail_outline,
  'github' || 'huggingface' => Icons.code,
  'custom' => Icons.hub_outlined,
  'shopify' => Icons.shopping_bag_outlined,
  'amazon' ||
  'myntra' ||
  'ajio' ||
  'flipkart' ||
  'meesho' ||
  'nykaa' => Icons.storefront_outlined,
  _ => Icons.extension_outlined,
};

Tone connectorTone(ConnectorStatus status) => switch (status) {
  ConnectorStatus.connected => Tone.good,
  ConnectorStatus.needsAuth || ConnectorStatus.ended => Tone.warn,
  ConnectorStatus.error => Tone.bad,
  ConnectorStatus.coming => Tone.neutral,
};

/// The name a kind has in the directory.
String directoryTitle(ConnectorKind kind, {int accounts = 0}) =>
    switch (kind.kind) {
      'google' => 'Google: Gmail, Drive, Calendar, Docs, Meet',
      'custom' => 'Custom MCP server',
      _ when kind.isSession && accounts > 1 =>
        '${kind.name} ($accounts accounts)',
      _ => kind.name,
    };

/// The PC command that captures a Myntra account's session.
String myntraSessionCommand(String account) =>
    'python scripts/myntra/myntra_session.py '
    '${account.isEmpty ? 'MAIN' : account.toUpperCase()}';

/// A check time in local time, e.g. `20 Dec, 08:01`.
String formatCheckTime(DateTime time) {
  const months = [
    'Jan',
    'Feb',
    'Mar',
    'Apr',
    'May',
    'Jun',
    'Jul',
    'Aug',
    'Sep',
    'Oct',
    'Nov',
    'Dec',
  ];
  final t = time.toLocal();
  String two(int n) => n.toString().padLeft(2, '0');
  return '${t.day} ${months[t.month - 1]}, ${two(t.hour)}:${two(t.minute)}';
}

/// The next free id for another account of a kind: `google_2`, `google_3`, ...
String nextConnectorId(String base, Iterable<String> taken) {
  final used = taken.toSet();
  if (!used.contains(base)) return base;
  for (var n = 2; ; n++) {
    final id = '${base}_$n';
    if (!used.contains(id)) return id;
  }
}

/// `mcp_` and a slug of the name, at most 32 characters, unique among [taken].
String customConnectorId(String name, Iterable<String> taken) {
  var slug = name
      .trim()
      .toLowerCase()
      .replaceAll(RegExp(r'[^a-z0-9]+'), '_')
      .replaceAll(RegExp(r'^_+|_+$'), '');
  if (slug.isEmpty) slug = 'server';
  var base = 'mcp_$slug';
  if (base.length > 28) {
    base = base.substring(0, 28).replaceAll(RegExp(r'_+$'), '');
  }
  return nextConnectorId(base, taken);
}

/// A store as typed (`yourstore`, `yourstore.myshopify.com` or its admin URL), trimmed and lower case;
/// null when it cannot be a Shopify store name.
String? shopifyStoreInput(String input) {
  final s = input
      .trim()
      .toLowerCase()
      .replaceFirst(RegExp(r'^https?://'), '')
      .replaceFirst(RegExp(r'[/?#].*$'), '');
  return RegExp(r'^[a-z0-9][a-z0-9-]{0,60}(\.myshopify\.com)?$').hasMatch(s)
      ? s
      : null;
}

/// Rows shown under "Connected": saved rows that are connected, ended or failing, and a custom server
/// that was added but not signed in yet (so it can be finished or removed).
bool _listedAsConnected(EdotsConnector c) =>
    c.saved &&
    (const {
          ConnectorStatus.connected,
          ConnectorStatus.ended,
          ConnectorStatus.error,
        }.contains(c.status) ||
        (c.kind == 'custom' && c.status == ConnectorStatus.needsAuth));

/// eDots' connectors: the owner's other apps (seller portals, Google, GitHub, Hugging Face, any MCP server) and,
/// tool by tool, what eDots may use freely, what waits for Approve and what is off.
class EdotsConnectorsScreen extends ConsumerStatefulWidget {
  const EdotsConnectorsScreen({super.key});

  @override
  ConsumerState<EdotsConnectorsScreen> createState() =>
      _EdotsConnectorsScreenState();
}

class _EdotsConnectorsScreenState extends ConsumerState<EdotsConnectorsScreen>
    with WidgetsBindingObserver {
  /// The connector id (or kind) being worked on.
  String? _busy;

  /// A sign-in that was opened in the browser and is not finished yet.
  ({String id, String name})? _pending;
  bool _settling = false;

  EdotsClient get _client => ref.read(edotsClientProvider);
  void _reload() => ref.invalidate(edotsConnectorsProvider);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && _pending != null) _reload();
  }

  void _say(String text) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
  }

  Future<T?> _run<T>(String key, Future<T> Function() work) async {
    setState(() => _busy = key);
    try {
      return await work();
    } on EdotsException catch (error) {
      _reload();
      if (mounted) showEdotsError(context, error);
    } catch (error) {
      _reload();
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _busy = null);
    }
    return null;
  }

  /// Once the list shows the pending sign-in as connected, the banner goes and a snackbar says so.
  void _settlePending(ConnectorList data) {
    final pending = _pending;
    if (pending == null || _settling) return;
    final row = data.connectors.where((c) => c.id == pending.id).firstOrNull;
    if (row == null || !row.connected) return;
    _settling = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _settling = false;
      if (!mounted || _pending != pending) return;
      setState(() => _pending = null);
      _say('${pending.name} is connected.');
    });
  }

  /// A saved row of [kind] whose sign-in was never finished; Connect continues with it.
  EdotsConnector? _unfinished(ConnectorList list, String kind) => list
      .rowsOf(kind)
      .where((c) => c.saved && c.status == ConnectorStatus.needsAuth)
      .firstOrNull;

  /// Connect for an OAuth kind: Google asks for the services, Shopify for the store; the row is saved first
  /// when it is new, then the provider's sign-in page opens in the browser.
  Future<void> _signIn(
    ConnectorList list,
    String kind, {
    EdotsConnector? existing,
  }) async {
    final catalogKind = list.kind(kind);
    final row = existing ?? _unfinished(list, kind);
    final id =
        row?.id ?? nextConnectorId(kind, list.connectors.map((c) => c.id));
    final number = id == kind ? '' : ' ${id.split('_').last}';

    var services = row?.services ?? const <String>[];
    if (kind == 'google') {
      final offered = catalogKind?.services ?? const <String>[];
      final picked = await showDialog<List<String>>(
        context: context,
        builder: (context) => _ServicesDialog(
          offered: offered.isEmpty
              ? googleServiceLabels.keys.toList()
              : offered,
          chosen: services.isNotEmpty
              ? services
              : googleServiceLabels.keys.toList(),
        ),
      );
      if (picked == null || !mounted) return;
      services = picked;
    }

    String? shop;
    if (kind == 'shopify') {
      // a connected store keeps its name; only a new or unfinished one asks for it
      if (row != null && row.connected && row.shop.isNotEmpty) {
        shop = row.shop;
      } else {
        shop = await showDialog<String>(
          context: context,
          builder: (context) => _ShopDialog(initial: row?.shop ?? ''),
        );
        if (shop == null || !mounted) return;
      }
    }

    final name = switch (kind) {
      'google' => 'Google$number',
      'amazon' => 'Amazon Seller$number',
      'shopify' => shop!.replaceFirst('.myshopify.com', ''),
      _ => row?.name ?? catalogKind?.name ?? kind,
    };
    final displayName = row?.name.isNotEmpty == true ? row!.name : name;
    final result = await _run(id, () async {
      if (row == null || !row.saved) {
        await _client.saveConnector(
          EdotsConnector(
            id: id,
            kind: kind,
            name: name,
            url: catalogKind?.defaultUrl ?? '',
            auth: 'oauth',
            services: kind == 'google' ? services : const [],
            config: shop != null ? {'shop': shop} : const {},
          ),
          revision: 0,
        );
      } else if (kind == 'google' && !listEquals(services, row.services)) {
        await _client.saveConnector(
          row.copyWith(services: services),
          revision: row.revision,
        );
      }
      return _client.startConnectorOAuth(id, shop: shop);
    });
    if (result == null || !mounted) return;
    await _handleOAuth(id, displayName, kind, result);
  }

  Future<void> _handleOAuth(
    String id,
    String name,
    String kind,
    ConnectorOAuthResult result,
  ) async {
    switch (result) {
      case ConnectorOAuthUrl(:final url):
        setState(() => _pending = (id: id, name: name));
        var opened = false;
        try {
          opened = await ref.read(edotsOpenUrlProvider)(Uri.parse(url));
        } catch (_) {
          opened = false;
        }
        if (!opened && mounted) {
          await showDialog<void>(
            context: context,
            builder: (context) => _LinkDialog(url: url),
          );
        }
      case ConnectorOAuthFallback(:final error):
        _reload();
        await _connectToken(id, name, kind, reason: error);
      case ConnectorOAuthConnected():
        _reload();
        _say('$name is connected.');
    }
  }

  /// A server with no sign-in eDots can use: the owner pastes a token.
  Future<void> _connectToken(
    String id,
    String name,
    String kind, {
    String reason = '',
  }) async {
    final token = await showDialog<String>(
      context: context,
      builder: (context) =>
          _TokenDialog(name: name, kind: kind, reason: reason),
    );
    if (token == null || token.trim().isEmpty || !mounted) return;
    await _run(id, () async {
      await _client.setConnectorToken(id, token.trim());
      _reload();
      _say('$name is connected.');
    });
  }

  Future<void> _addCustom(ConnectorList list) async {
    final input = await showDialog<_CustomServer>(
      context: context,
      builder: (context) => const _CustomServerDialog(),
    );
    if (input == null || !mounted) return;
    final id = customConnectorId(input.name, list.connectors.map((c) => c.id));
    final result = await _run(id, () async {
      await _client.saveConnector(
        EdotsConnector(
          id: id,
          kind: 'custom',
          name: input.name,
          url: input.url,
          auth: 'oauth',
        ),
        revision: 0,
      );
      if (input.token.isNotEmpty) {
        await _client.setConnectorToken(id, input.token);
        _reload();
        _say('${input.name} is connected.');
        return null;
      }
      return _client.startConnectorOAuth(id);
    });
    if (result == null || !mounted) return;
    await _handleOAuth(id, input.name, 'custom', result);
  }

  Future<void> _disconnect(EdotsConnector connector) async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Disconnect ${connector.name}?'),
        content: Text(
          connector.kind == 'google'
              ? 'eDots stops using this Google account and its sign-in is '
                    'revoked. You can connect it again later.'
              : 'eDots stops using this app and its sign-in is removed. You '
                    'can connect it again later.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Keep it'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Disconnect'),
          ),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    await _run(connector.id, () async {
      await _client.deleteConnector(connector.id);
      _reload();
      _say('${connector.name} is disconnected.');
    });
  }

  /// A session portal: the plain steps to sign in again, and Check again.
  Future<void> _reconnect(EdotsConnector row, bool canManage) async {
    final check = await showModalBottomSheet<bool>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (context) =>
          _ReconnectSheet(connector: row, canManage: canManage),
    );
    if (check != true || !mounted) return;
    await _run(row.id, () async {
      await _client.checkConnector(row.id);
      _say('Login check started, result in about 3 minutes');
    });
  }

  Future<void> _comingSoon(ConnectorKind kind) => showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (context) => _ComingSoonSheet(kind: kind),
  );

  Future<void> _openDetail(
    EdotsConnector connector,
    ConnectorKind? kind,
    bool canManage,
  ) async {
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (context) => _ConnectorSheet(
        connector: connector,
        workings: kind?.workings ?? const [],
        canManage: canManage,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final list = ref.watch(edotsConnectorsProvider);
    final canManage = edotsCanManage(ref);
    final theme = Theme.of(context);
    return PageBody(
      maxWidth: 900,
      children: [
        const EdotsTabs(current: '/app/edots/connectors'),
        const SampleBanner(),
        PageHeading(
          'Connectors',
          subtitle:
              'The apps eDots may use for you. Tap Connect and sign in on the '
              "app's own page. Reading runs at once; sending, posting or "
              'deleting waits for your Approve.',
          action: IconButton(
            tooltip: 'Refresh',
            onPressed: _reload,
            icon: const Icon(LucideIcons.refreshCw, size: 18),
          ),
        ),
        EdotsAsync<ConnectorList>(
          value: list,
          onRetry: _reload,
          builder: (data) {
            _settlePending(data);
            final connected = data.connectors
                .where(_listedAsConnected)
                .toList();
            final grouped = {for (final g in connectorDirectory) ...g.$2};
            final others = [
              for (final k in data.catalog)
                if (!grouped.contains(k.kind)) k.kind,
            ];
            final groups = [
              ...connectorDirectory,
              if (others.isNotEmpty) ('Other', others),
            ];
            final pending = _pending;
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (pending != null) ...[
                  NotePanel(
                    'Finish signing in to ${pending.name} in your browser, '
                    'then come back here.',
                    key: const Key('edots-signin-banner'),
                    action: 'Done, refresh',
                    onAction: () {
                      setState(() => _pending = null);
                      _reload();
                    },
                  ),
                  const SizedBox(height: 12),
                ],
                SectionHeading('Connected (${connected.length})'),
                if (connected.isEmpty)
                  const NotePanel(
                    'Nothing is connected yet. Pick an app in the directory '
                    'below.',
                  ),
                for (final connector in connected)
                  _ConnectorTile(
                    connector: connector,
                    busy: _busy == connector.id,
                    canManage: canManage,
                    onConnect: () => connector.isSession
                        ? _reconnect(connector, canManage)
                        : _signIn(data, connector.kind, existing: connector),
                    onDisconnect: () => _disconnect(connector),
                    onOpen: () => _openDetail(
                      connector,
                      data.kind(connector.kind),
                      canManage,
                    ),
                  ),
                const SizedBox(height: 20),
                const SectionHeading('Directory'),
                for (final (title, kinds) in groups)
                  if (kinds.any((k) => data.kind(k) != null)) ...[
                    Padding(
                      padding: const EdgeInsets.only(top: 4, bottom: 6),
                      child: Text(
                        title,
                        style: theme.textTheme.labelLarge?.copyWith(
                          color: theme.colorScheme.onSurfaceVariant,
                        ),
                      ),
                    ),
                    for (final kind in kinds)
                      if (data.kind(kind) case final k?)
                        _DirectoryEntry(
                          kind: k,
                          rows: data.rowsOf(kind),
                          busy:
                              _busy == kind ||
                              data.rowsOf(kind).any((r) => r.id == _busy),
                          canManage: canManage,
                          onConnect: () => _signIn(data, kind),
                          onAddCustom: () => _addCustom(data),
                          onReconnect: (row) => _reconnect(row, canManage),
                          onComingSoon: () => _comingSoon(k),
                          onOpen: (row) => _openDetail(row, k, canManage),
                        ),
                    const SizedBox(height: 8),
                  ],
                if (!canManage)
                  Text(
                    'Only a role that can change eDots settings can connect '
                    'or disconnect apps.',
                    style: theme.textTheme.bodySmall,
                  ),
              ],
            );
          },
        ),
      ],
    );
  }
}

/// A first-letter avatar with a small icon of the kind (no brand logos).
class ConnectorAvatar extends StatelessWidget {
  const ConnectorAvatar({super.key, required this.kind, required this.label});
  final String kind, label;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final letter = label.trim().isEmpty
        ? '?'
        : label.trim().substring(0, 1).toUpperCase();
    return SizedBox(
      width: 44,
      height: 44,
      child: Stack(
        children: [
          Container(
            width: 40,
            height: 40,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: scheme.secondaryContainer,
              borderRadius: BorderRadius.circular(12),
            ),
            child: Text(
              letter,
              style: TextStyle(
                fontSize: 18,
                fontWeight: FontWeight.w700,
                color: scheme.onSecondaryContainer,
              ),
            ),
          ),
          Positioned(
            right: 0,
            bottom: 0,
            child: Container(
              width: 20,
              height: 20,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: scheme.surface,
                shape: BoxShape.circle,
                border: Border.all(color: scheme.outlineVariant),
              ),
              child: Icon(
                connectorIcon(kind),
                size: 12,
                color: scheme.onSurfaceVariant,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _Spinner extends StatelessWidget {
  const _Spinner();

  @override
  Widget build(BuildContext context) => const Padding(
    padding: EdgeInsets.all(10),
    child: SizedBox(
      width: 16,
      height: 16,
      child: CircularProgressIndicator(strokeWidth: 2),
    ),
  );
}

ShapeBorder _cardShape(BuildContext context) => RoundedRectangleBorder(
  borderRadius: BorderRadius.circular(14),
  side: BorderSide(color: Theme.of(context).colorScheme.outlineVariant),
);

/// One saved connector under "Connected".
class _ConnectorTile extends StatelessWidget {
  const _ConnectorTile({
    required this.connector,
    required this.busy,
    required this.canManage,
    required this.onConnect,
    required this.onDisconnect,
    required this.onOpen,
  });
  final EdotsConnector connector;
  final bool busy, canManage;
  final VoidCallback onConnect, onDisconnect, onOpen;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final session = connector.isSession;
    final details = [
      if (connector.account.isNotEmpty && !session)
        connector.account
      else if (!session)
        'No account yet',
      if (connector.services.isNotEmpty)
        connector.services.map((s) => googleServiceLabels[s] ?? s).join(', '),
      if (connector.shop.isNotEmpty && connector.kind == 'shopify')
        connector.shop,
      if (session)
        connector.checked == null
            ? 'Not checked yet'
            : 'Checked ${formatCheckTime(connector.checked!)}',
      if (connector.toolCache.isNotEmpty) '${connector.toolCache.length} tools',
      if (!connector.enabled) 'switched off',
    ];
    final showError =
        connector.lastError.isNotEmpty &&
        (connector.status == ConnectorStatus.error ||
            connector.status == ConnectorStatus.ended);
    return Card(
      key: Key('edots-tile-${connector.id}'),
      elevation: 0,
      margin: const EdgeInsets.symmetric(vertical: 4),
      shape: _cardShape(context),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ListTile(
            contentPadding: const EdgeInsets.fromLTRB(16, 4, 16, 0),
            leading: ConnectorAvatar(
              kind: connector.kind,
              label: connector.name,
            ),
            title: Text(connector.name),
            subtitle: Text(
              details.join(' · '),
              style: theme.textTheme.bodySmall,
            ),
            onTap: onOpen,
          ),
          if (showError)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 4),
              child: Text(
                connector.lastError,
                style: theme.textTheme.bodySmall?.copyWith(
                  color: theme.colorScheme.error,
                ),
              ),
            ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 8, 6),
            child: Row(
              children: [
                Flexible(
                  child: StatusPill(
                    connector.status.label,
                    tone: connectorTone(connector.status),
                  ),
                ),
                const SizedBox(width: 4),
                Expanded(
                  child: OverflowBar(
                    alignment: MainAxisAlignment.end,
                    spacing: 4,
                    children: [
                      if (busy) const _Spinner(),
                      TextButton.icon(
                        onPressed: onOpen,
                        icon: const Icon(
                          LucideIcons.slidersHorizontal,
                          size: 16,
                        ),
                        label: Text(session ? 'Details' : 'Tools'),
                      ),
                      if (canManage && session)
                        TextButton.icon(
                          key: Key('edots-tile-reconnect-${connector.id}'),
                          onPressed: busy ? null : onConnect,
                          icon: const Icon(LucideIcons.refreshCw, size: 16),
                          label: const Text('Reconnect'),
                        ),
                      if (canManage && !session) ...[
                        TextButton.icon(
                          onPressed: busy ? null : onConnect,
                          icon: const Icon(LucideIcons.externalLink, size: 16),
                          label: Text(
                            connector.connected ? 'Sign in again' : 'Connect',
                          ),
                        ),
                        TextButton.icon(
                          onPressed: busy ? null : onDisconnect,
                          icon: const Icon(LucideIcons.trash2, size: 16),
                          label: const Text('Disconnect'),
                        ),
                      ],
                    ],
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// One kind in the directory: avatar, name, one line, status and one primary button.
class _DirectoryEntry extends StatelessWidget {
  const _DirectoryEntry({
    required this.kind,
    required this.rows,
    required this.busy,
    required this.canManage,
    required this.onConnect,
    required this.onAddCustom,
    required this.onReconnect,
    required this.onComingSoon,
    required this.onOpen,
  });
  final ConnectorKind kind;
  final List<EdotsConnector> rows;
  final bool busy, canManage;
  final VoidCallback onConnect, onAddCustom, onComingSoon;
  final void Function(EdotsConnector row) onReconnect, onOpen;

  (String, Tone) _summary() {
    if (kind.coming) return ('Coming soon', Tone.neutral);
    final connected = rows.where((r) => r.connected).length;
    if (kind.isSession) {
      if (rows.length > 1) {
        return (
          '$connected of ${rows.length} connected',
          connected == rows.length ? Tone.good : Tone.warn,
        );
      }
      final row = rows.firstOrNull;
      if (row == null) return ('Not connected', Tone.neutral);
      return (row.status.label, connectorTone(row.status));
    }
    if (connected > 0) {
      return (connected == 1 ? 'Connected' : '$connected connected', Tone.good);
    }
    if (rows.any((r) => r.saved && r.status != ConnectorStatus.needsAuth)) {
      final row = rows.firstWhere(
        (r) => r.saved && r.status != ConnectorStatus.needsAuth,
      );
      return (row.status.label, connectorTone(row.status));
    }
    if (rows.any((r) => r.saved)) return ('Needs sign-in', Tone.warn);
    return ('Not connected', Tone.neutral);
  }

  /// The session row Reconnect opens first: one that is not connected, else the first.
  EdotsConnector? get _reconnectRow =>
      rows.where((r) => !r.connected).firstOrNull ?? rows.firstOrNull;

  Widget? _button() {
    final key = Key('edots-connect-${kind.kind}');
    if (kind.coming) {
      return TextButton(
        key: key,
        onPressed: onComingSoon,
        child: const Text('Details'),
      );
    }
    if (kind.isSession) {
      final row = _reconnectRow;
      if (row == null) return null;
      return canManage
          ? FilledButton.tonal(
              key: key,
              onPressed: () => onReconnect(row),
              child: const Text('Reconnect'),
            )
          : TextButton(
              key: key,
              onPressed: () => onOpen(row),
              child: const Text('Details'),
            );
    }
    final connected = rows.where((r) => r.connected).toList();
    if (!kind.multiple && connected.isNotEmpty) {
      return OutlinedButton(
        key: key,
        onPressed: () => onOpen(connected.first),
        child: const Text('Manage'),
      );
    }
    if (!canManage) return null;
    final action = kind.kind == 'custom' ? onAddCustom : onConnect;
    if (kind.multiple && connected.isNotEmpty) {
      return OutlinedButton(
        key: key,
        onPressed: action,
        child: Text(
          kind.kind == 'custom' ? 'Add another server' : 'Add another account',
        ),
      );
    }
    return FilledButton(
      key: key,
      onPressed: action,
      child: const Text('Connect'),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final (label, tone) = _summary();
    final accounts = kind.isSession && rows.length > 1
        ? rows
        : const <EdotsConnector>[];
    final button = _button();
    final title = directoryTitle(kind, accounts: rows.length);
    return Card(
      key: Key('edots-dir-${kind.kind}'),
      elevation: 0,
      margin: const EdgeInsets.symmetric(vertical: 4),
      shape: _cardShape(context),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: kind.coming ? onComingSoon : null,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 12, 10),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  ConnectorAvatar(kind: kind.kind, label: kind.name),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(title, style: theme.textTheme.titleSmall),
                        if (kind.description.isNotEmpty)
                          Text(
                            kind.description,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodySmall,
                          ),
                      ],
                    ),
                  ),
                ],
              ),
              for (final row in accounts)
                InkWell(
                  key: Key('edots-reconnect-${row.id}'),
                  borderRadius: BorderRadius.circular(8),
                  onTap: () => onReconnect(row),
                  child: Padding(
                    padding: const EdgeInsets.fromLTRB(56, 6, 4, 6),
                    child: Row(
                      children: [
                        Expanded(
                          child: Text(
                            row.portalAccount.isNotEmpty
                                ? row.portalAccount
                                : row.name,
                            style: theme.textTheme.bodyMedium,
                          ),
                        ),
                        Flexible(
                          child: StatusPill(
                            row.status.label,
                            tone: connectorTone(row.status),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              const SizedBox(height: 8),
              // the button moves under the status on a narrow screen
              Wrap(
                alignment: WrapAlignment.spaceBetween,
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: 8,
                runSpacing: 6,
                children: [
                  StatusPill(label, tone: tone),
                  if (busy) const _Spinner() else ?button,
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A session portal's way back in: the plain steps, the last check and Check again. Never a password.
class _ReconnectSheet extends StatelessWidget {
  const _ReconnectSheet({required this.connector, required this.canManage});
  final EdotsConnector connector;
  final bool canManage;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    final checked = connector.checked;
    final steps = <Widget>[
      if (connector.kind == 'myntra') ...[
        const _Step(
          1,
          'On the PC, open the Ultron folder in a terminal and run:',
        ),
        _Command(myntraSessionCommand(connector.portalAccount)),
        const _Step(
          2,
          'Sign in to Myntra in the browser window it opens. The session is '
          'saved for Ultron and eDots.',
        ),
        const _Step(3, 'Come back here and tap Check again.'),
      ] else ...[
        _Step(
          1,
          'Only if the ${connector.kind == 'ajio' ? 'AJIO' : 'Flipkart'} '
          'password changed: update the GitHub secrets '
          '${portalSecretNames[connector.kind] ?? ''} (the Ultron repository: '
          'Settings > Secrets and variables > Actions).',
        ),
        const _Step(
          2,
          "Tap Check again: Ultron's login check signs in and reports back "
          'here.',
        ),
      ],
    ];
    return SafeArea(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(20, 0, 20, 20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                ConnectorAvatar(kind: connector.kind, label: connector.name),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(
                    'Reconnect ${connector.name}',
                    style: theme.textTheme.titleLarge,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10),
            Wrap(
              spacing: 8,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                StatusPill(
                  connector.status.label,
                  tone: connectorTone(connector.status),
                ),
                Text(
                  checked == null
                      ? 'Not checked yet'
                      : 'Last check: ${formatCheckTime(checked)}',
                  style: theme.textTheme.bodySmall,
                ),
              ],
            ),
            if (connector.lastError.isNotEmpty) ...[
              const SizedBox(height: 8),
              Text(
                connector.lastError,
                style: theme.textTheme.bodySmall?.copyWith(color: scheme.error),
              ),
            ],
            const SizedBox(height: 16),
            Text('To reconnect', style: theme.textTheme.titleSmall),
            const SizedBox(height: 6),
            ...steps,
            const SizedBox(height: 12),
            const NotePanel(
              'eDots never asks for your portal password and never keeps it.',
            ),
            const SizedBox(height: 16),
            OverflowBar(
              alignment: MainAxisAlignment.end,
              spacing: 8,
              children: [
                TextButton(
                  onPressed: () => Navigator.pop(context, false),
                  child: const Text('Close'),
                ),
                if (canManage)
                  FilledButton.icon(
                    key: const Key('edots-check-again'),
                    onPressed: () => Navigator.pop(context, true),
                    icon: const Icon(LucideIcons.refreshCw, size: 16),
                    label: const Text('Check again'),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _Step extends StatelessWidget {
  const _Step(this.number, this.text);
  final int number;
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(width: 22, child: Text('$number.')),
        Expanded(child: Text(text)),
      ],
    ),
  );
}

/// A command to type on the PC, with a copy button.
class _Command extends StatelessWidget {
  const _Command(this.command);
  final String command;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      margin: const EdgeInsets.fromLTRB(22, 4, 0, 4),
      padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHighest,
        borderRadius: BorderRadius.circular(10),
      ),
      child: Row(
        children: [
          Expanded(
            child: SelectableText(
              command,
              key: const Key('edots-session-command'),
              style: const TextStyle(fontFamily: 'monospace', fontSize: 13),
            ),
          ),
          IconButton(
            tooltip: 'Copy',
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: command));
              if (context.mounted) {
                ScaffoldMessenger.of(context).showSnackBar(
                  const SnackBar(content: Text('Command copied.')),
                );
              }
            },
            icon: const Icon(LucideIcons.copy, size: 16),
          ),
        ],
      ),
    );
  }
}

class _ComingSoonSheet extends StatelessWidget {
  const _ComingSoonSheet({required this.kind});
  final ConnectorKind kind;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(20, 0, 20, 20),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                ConnectorAvatar(kind: kind.kind, label: kind.name),
                const SizedBox(width: 12),
                Expanded(
                  child: Text(kind.name, style: theme.textTheme.titleLarge),
                ),
                const StatusPill('Coming soon'),
              ],
            ),
            const SizedBox(height: 12),
            Text(
              'Ultron has no client for this portal yet, so eDots cannot use '
              'it. It shows up here as soon as a read-only client (orders, '
              'returns, payments) and its login check are built.',
            ),
            const SizedBox(height: 12),
            Align(
              alignment: Alignment.centerRight,
              child: TextButton(
                onPressed: () => Navigator.pop(context),
                child: const Text('Close'),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// One connector's tools, each On, Ask (waits for Approve) or Off. Locked tools always ask. A session portal
/// also lists its Ultron workings (read only).
class _ConnectorSheet extends ConsumerStatefulWidget {
  const _ConnectorSheet({
    required this.connector,
    required this.workings,
    required this.canManage,
  });
  final EdotsConnector connector;
  final List<String> workings;
  final bool canManage;

  @override
  ConsumerState<_ConnectorSheet> createState() => _ConnectorSheetState();
}

class _ConnectorSheetState extends ConsumerState<_ConnectorSheet> {
  late final Map<String, String> _modes = {
    for (final tool in widget.connector.toolCache)
      tool.name: widget.connector.modeOf(tool),
  };
  late bool _enabled = widget.connector.enabled;
  bool _changed = false;
  bool _saving = false;

  Future<void> _save() async {
    final connector = widget.connector;
    setState(() => _saving = true);
    final messenger = ScaffoldMessenger.of(context);
    final navigator = Navigator.of(context);
    try {
      final tools = {
        ...connector.tools,
        for (final tool in connector.toolCache)
          if (!tool.locked) tool.name: _modes[tool.name] ?? tool.defaultMode,
      };
      await ref
          .read(edotsClientProvider)
          .saveConnector(
            connector.copyWith(tools: tools, enabled: _enabled),
            revision: connector.revision,
          );
      ref.invalidate(edotsConnectorsProvider);
      messenger.showSnackBar(
        SnackBar(content: Text('Saved the ${connector.name} settings.')),
      );
      navigator.pop();
    } on EdotsException catch (error) {
      if (error.stale) {
        ref.invalidate(edotsConnectorsProvider);
        messenger.showSnackBar(
          const SnackBar(
            content: Text(
              'This connector changed somewhere else. It was reloaded; '
              'open it again to make your change.',
            ),
          ),
        );
        navigator.pop();
      } else {
        messenger.showSnackBar(SnackBar(content: Text(error.message)));
      }
    } catch (_) {
      messenger.showSnackBar(
        const SnackBar(content: Text('Something went wrong. Try again.')),
      );
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final connector = widget.connector;
    final theme = Theme.of(context);
    final tools = connector.toolCache;
    final session = connector.isSession;
    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: .7,
      minChildSize: .4,
      maxChildSize: .95,
      builder: (context, controller) => ListView(
        controller: controller,
        padding: const EdgeInsets.fromLTRB(20, 0, 20, 24),
        children: [
          Row(
            children: [
              ConnectorAvatar(kind: connector.kind, label: connector.name),
              const SizedBox(width: 10),
              Expanded(
                child: Text(connector.name, style: theme.textTheme.titleLarge),
              ),
              Flexible(
                child: StatusPill(
                  connector.status.label,
                  tone: connectorTone(connector.status),
                ),
              ),
            ],
          ),
          if (connector.account.isNotEmpty && !session) ...[
            const SizedBox(height: 4),
            Text(connector.account, style: theme.textTheme.bodySmall),
          ],
          if (session) ...[
            const SizedBox(height: 4),
            Text(
              connector.checked == null
                  ? 'Not checked yet'
                  : 'Last check: ${formatCheckTime(connector.checked!)}',
              style: theme.textTheme.bodySmall,
            ),
          ],
          const SizedBox(height: 8),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(
              session ? 'eDots may use this portal' : 'eDots may use this app',
            ),
            value: _enabled,
            onChanged: widget.canManage
                ? (value) => setState(() {
                    _enabled = value;
                    _changed = true;
                  })
                : null,
          ),
          if (session && widget.workings.isNotEmpty) ...[
            const SizedBox(height: 4),
            Text('Ultron workings', style: theme.textTheme.titleSmall),
            const SizedBox(height: 4),
            Text(
              'eDots runs these through Ultron: an automatic one at once, any '
              'other waits for your Approve.',
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 8),
            Wrap(
              key: const Key('edots-connector-workings'),
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final working in widget.workings)
                  Chip(
                    label: Text(working),
                    visualDensity: VisualDensity.compact,
                  ),
              ],
            ),
            const SizedBox(height: 12),
          ],
          if (!session || tools.isNotEmpty) ...[
            const SizedBox(height: 4),
            Text(
              'On: eDots uses the tool freely. Ask: it waits for your Approve. '
              'Off: never used. Tools that send in your name or delete always '
              'ask.',
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 12),
          ],
          if (tools.isEmpty && !session)
            const NotePanel(
              'No tool list yet. eDots reads it the next time it uses this '
              'app after it is connected.',
            ),
          for (final tool in tools)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 6),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.center,
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Flexible(
                              child: Text(
                                tool.name,
                                style: theme.textTheme.titleSmall,
                              ),
                            ),
                            if (tool.locked) ...[
                              const SizedBox(width: 6),
                              const Icon(LucideIcons.lockKeyhole, size: 14),
                            ],
                          ],
                        ),
                        if (tool.description.isNotEmpty)
                          Text(
                            tool.description,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.bodySmall,
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(width: 8),
                  SegmentedButton<String>(
                    key: Key('edots-tool-${tool.name}'),
                    showSelectedIcon: false,
                    style: const ButtonStyle(
                      visualDensity: VisualDensity.compact,
                    ),
                    segments: [
                      for (final mode
                          in tool.locked ? const ['ask'] : connectorToolModes)
                        ButtonSegment(
                          value: mode,
                          label: Text(switch (mode) {
                            'on' => 'On',
                            'ask' => 'Ask',
                            _ => 'Off',
                          }),
                        ),
                    ],
                    selected: {
                      tool.locked
                          ? 'ask'
                          : (_modes[tool.name] ?? tool.defaultMode),
                    },
                    onSelectionChanged: widget.canManage && !tool.locked
                        ? (value) => setState(() {
                            _modes[tool.name] = value.first;
                            _changed = true;
                          })
                        : null,
                  ),
                ],
              ),
            ),
          if (widget.canManage) ...[
            const SizedBox(height: 16),
            Align(
              alignment: Alignment.centerRight,
              child: FilledButton.icon(
                key: const Key('edots-connector-save'),
                onPressed: _changed && !_saving ? _save : null,
                icon: _saving
                    ? const SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(LucideIcons.save, size: 16),
                label: const Text('Save'),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

class _ServicesDialog extends StatefulWidget {
  const _ServicesDialog({required this.offered, required this.chosen});
  final List<String> offered, chosen;

  @override
  State<_ServicesDialog> createState() => _ServicesDialogState();
}

class _ServicesDialogState extends State<_ServicesDialog> {
  late final Set<String> _chosen = {
    ...widget.chosen.where(widget.offered.contains),
  };

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Connect Google'),
    content: SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'Choose what eDots may use in this Google account. Google asks '
            'you to sign in next.',
          ),
          const SizedBox(height: 8),
          for (final service in widget.offered)
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              title: Text(googleServiceLabels[service] ?? service),
              value: _chosen.contains(service),
              onChanged: (value) => setState(() {
                if (value == true) {
                  _chosen.add(service);
                } else {
                  _chosen.remove(service);
                }
              }),
            ),
        ],
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: _chosen.isEmpty
            ? null
            : () => Navigator.pop(context, [
                for (final service in widget.offered)
                  if (_chosen.contains(service)) service,
              ]),
        child: const Text('Sign in with Google'),
      ),
    ],
  );
}

/// Shopify: the store's name before the install page.
class _ShopDialog extends StatefulWidget {
  const _ShopDialog({required this.initial});
  final String initial;

  @override
  State<_ShopDialog> createState() => _ShopDialogState();
}

class _ShopDialogState extends State<_ShopDialog> {
  final _form = GlobalKey<FormState>();
  late final _store = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _store.dispose();
    super.dispose();
  }

  void _submit() {
    if (_form.currentState?.validate() != true) return;
    Navigator.pop(context, shopifyStoreInput(_store.text));
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Connect Shopify'),
    content: Form(
      key: _form,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            "Type the store's name. Shopify asks you to approve eDots next.",
          ),
          const SizedBox(height: 12),
          TextFormField(
            key: const Key('edots-shopify-store'),
            controller: _store,
            autofocus: true,
            autocorrect: false,
            keyboardType: TextInputType.url,
            decoration: const InputDecoration(
              labelText: 'Store',
              hintText: 'yourstore or yourstore.myshopify.com',
            ),
            validator: (value) => shopifyStoreInput(value ?? '') == null
                ? 'The store name, e.g. yourstore.myshopify.com'
                : null,
            onFieldSubmitted: (_) => _submit(),
          ),
        ],
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(
        onPressed: _submit,
        child: const Text('Continue to Shopify'),
      ),
    ],
  );
}

class _TokenDialog extends StatefulWidget {
  const _TokenDialog({
    required this.name,
    required this.kind,
    this.reason = '',
  });
  final String name, kind;

  /// Why the server's own sign-in cannot be used (the worker's words).
  final String reason;

  @override
  State<_TokenDialog> createState() => _TokenDialogState();
}

class _TokenDialogState extends State<_TokenDialog> {
  final _token = TextEditingController();
  bool _hidden = true;

  @override
  void dispose() {
    _token.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final hint = switch (widget.kind) {
      'github' =>
        'A fine-grained token from GitHub > Settings > Developer settings, '
            'with only the repositories eDots should see.',
      'huggingface' =>
        'An access token from Hugging Face > Settings > Access Tokens '
            '(type Read is enough to read).',
      _ => 'The token this server asks for.',
    };
    final theme = Theme.of(context);
    return AlertDialog(
      title: Text('Connect ${widget.name}'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (widget.reason.isNotEmpty) ...[
              Text(
                widget.reason,
                key: const Key('edots-token-reason'),
                style: theme.textTheme.bodyMedium?.copyWith(
                  color: theme.colorScheme.onSurfaceVariant,
                ),
              ),
              const SizedBox(height: 8),
            ],
            Text(hint),
            const SizedBox(height: 12),
            TextField(
              key: const Key('edots-connector-token'),
              controller: _token,
              obscureText: _hidden,
              autocorrect: false,
              enableSuggestions: false,
              decoration: InputDecoration(
                labelText: 'Token',
                helperText: 'Kept encrypted; the app never shows it again.',
                suffixIcon: IconButton(
                  tooltip: _hidden ? 'Show' : 'Hide',
                  onPressed: () => setState(() => _hidden = !_hidden),
                  icon: Icon(
                    _hidden ? LucideIcons.eye : LucideIcons.eyeOff,
                    size: 18,
                  ),
                ),
              ),
              onSubmitted: (value) {
                if (value.trim().isNotEmpty) {
                  Navigator.pop(context, value.trim());
                }
              },
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Cancel'),
        ),
        ValueListenableBuilder<TextEditingValue>(
          valueListenable: _token,
          builder: (context, value, _) => FilledButton(
            onPressed: value.text.trim().isEmpty
                ? null
                : () => Navigator.pop(context, value.text.trim()),
            child: const Text('Save token'),
          ),
        ),
      ],
    );
  }
}

typedef _CustomServer = ({String name, String url, String token});

class _CustomServerDialog extends StatefulWidget {
  const _CustomServerDialog();

  @override
  State<_CustomServerDialog> createState() => _CustomServerDialogState();
}

class _CustomServerDialogState extends State<_CustomServerDialog> {
  final _form = GlobalKey<FormState>();
  final _name = TextEditingController();
  final _url = TextEditingController();
  final _token = TextEditingController();

  @override
  void dispose() {
    _name.dispose();
    _url.dispose();
    _token.dispose();
    super.dispose();
  }

  void _submit() {
    if (_form.currentState?.validate() != true) return;
    Navigator.pop<_CustomServer>(context, (
      name: _name.text.trim(),
      url: _url.text.trim(),
      token: _token.text.trim(),
    ));
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Add custom MCP server'),
    content: Form(
      key: _form,
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextFormField(
              key: const Key('edots-custom-name'),
              controller: _name,
              decoration: const InputDecoration(labelText: 'Name'),
              validator: (value) {
                final text = value?.trim() ?? '';
                if (text.isEmpty || text.length > 60) {
                  return 'A name of 1 to 60 characters';
                }
                return null;
              },
            ),
            TextFormField(
              key: const Key('edots-custom-url'),
              controller: _url,
              keyboardType: TextInputType.url,
              autocorrect: false,
              decoration: const InputDecoration(
                labelText: 'Server URL',
                hintText: 'https://example.com/mcp',
              ),
              validator: (value) {
                final uri = Uri.tryParse(value?.trim() ?? '');
                if (uri == null || uri.scheme != 'https' || uri.host.isEmpty) {
                  return 'An https address';
                }
                return null;
              },
            ),
            TextFormField(
              key: const Key('edots-custom-token'),
              controller: _token,
              obscureText: true,
              autocorrect: false,
              enableSuggestions: false,
              decoration: const InputDecoration(
                labelText: 'Token (optional)',
                helperText:
                    "Leave empty: eDots tries the server's own sign-in first.",
                helperMaxLines: 2,
              ),
            ),
          ],
        ),
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Cancel'),
      ),
      FilledButton(onPressed: _submit, child: const Text('Connect')),
    ],
  );
}

/// Shown when the browser could not be opened: the sign-in link to copy.
class _LinkDialog extends StatelessWidget {
  const _LinkDialog({required this.url});
  final String url;

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: const Text('Open this link to sign in'),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text(
          'The browser could not be opened. Copy the link, open it in a '
          'browser and sign in, then come back and refresh.',
        ),
        const SizedBox(height: 12),
        SelectableText(url, style: Theme.of(context).textTheme.bodySmall),
      ],
    ),
    actions: [
      TextButton(
        onPressed: () async {
          await Clipboard.setData(ClipboardData(text: url));
          if (context.mounted) Navigator.pop(context);
        },
        child: const Text('Copy link'),
      ),
      FilledButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Done'),
      ),
    ],
  );
}
