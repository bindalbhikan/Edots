import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:lucide_icons_flutter/lucide_icons.dart';
import 'package:material_ui/material_ui.dart';

import '../ui/components.dart';
import 'client.dart';
import 'models.dart';
import 'providers.dart';
import 'widgets.dart';

/// eDots' sub-agents: the built-in ones and the ones the owner added.
class EdotsAgentsScreen extends ConsumerWidget {
  const EdotsAgentsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final catalogue = ref.watch(edotsAgentsProvider);
    final canManage = edotsCanManage(ref);
    return PageBody(
      maxWidth: 900,
      children: [
        const EdotsTabs(current: '/app/edots/agents'),
        const SampleBanner(),
        PageHeading(
          'Agents',
          subtitle:
              'eDots hands parts of a task to these agents. Each sees only '
              'its own tools and portals, and cannot approve anything.',
          action: canManage
              ? FilledButton.icon(
                  key: const Key('edots-new-agent'),
                  onPressed: () => context.go('/app/edots/agents/new'),
                  icon: const Icon(LucideIcons.plus, size: 16),
                  label: const Text('New agent'),
                )
              : null,
        ),
        EdotsAsync<AgentCatalogue>(
          value: catalogue,
          onRetry: () => ref.invalidate(edotsAgentsProvider),
          builder: (data) {
            if (data.agents.isEmpty) {
              return const NotePanel('No agents yet.');
            }
            final mine = data.agents.where((a) => !a.builtIn).toList();
            final builtIn = data.agents.where((a) => a.builtIn).toList();
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (mine.isNotEmpty) ...[
                  SectionHeading('Added by you (${mine.length})'),
                  for (final agent in mine) _AgentTile(agent: agent),
                  const SizedBox(height: 12),
                ],
                SectionHeading('Built in (${builtIn.length})'),
                for (final agent in builtIn) _AgentTile(agent: agent),
              ],
            );
          },
        ),
      ],
    );
  }
}

class _AgentTile extends StatelessWidget {
  const _AgentTile({required this.agent});
  final AgentProfile agent;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return Card(
      elevation: 0,
      margin: const EdgeInsets.symmetric(vertical: 4),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(14),
        side: BorderSide(color: theme.colorScheme.outlineVariant),
      ),
      child: ListTile(
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
        leading: const Icon(LucideIcons.bot),
        title: Text(agent.name),
        subtitle: Text(
          '${agent.role}\n${agent.tools.length} tools · '
          '${aiTierLabels[agent.tier] ?? agent.tier} · '
          '${agent.dailyModelCalls} model calls a day',
          maxLines: 3,
          overflow: TextOverflow.ellipsis,
          style: theme.textTheme.bodySmall,
        ),
        isThreeLine: true,
        trailing: StatusPill(
          agent.enabled ? 'On' : 'Off',
          tone: agent.enabled ? Tone.good : Tone.neutral,
        ),
        onTap: () =>
            context.go('/app/edots/agents/${Uri.encodeComponent(agent.id)}'),
      ),
    );
  }
}

/// New agent, or edit one: name and job, tools, portals, actions, model tier, approval rules and limits.
class EdotsAgentEditScreen extends ConsumerWidget {
  const EdotsAgentEditScreen({super.key, this.agentId});

  /// Null for a new agent.
  final String? agentId;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final catalogue = ref.watch(edotsAgentsProvider);
    return PageBody(
      maxWidth: 760,
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            onPressed: () => context.go('/app/edots/agents'),
            icon: const Icon(LucideIcons.arrowLeft, size: 16),
            label: const Text('All agents'),
          ),
        ),
        const SampleBanner(),
        EdotsAsync<AgentCatalogue>(
          value: catalogue,
          onRetry: () => ref.invalidate(edotsAgentsProvider),
          builder: (data) {
            final existing = agentId == null
                ? null
                : data.agents.where((a) => a.id == agentId).firstOrNull;
            if (agentId != null && existing == null) {
              return const NotePanel(
                'This agent does not exist.',
                warning: true,
              );
            }
            return _AgentForm(
              key: ValueKey('${existing?.id}-${existing?.revision}'),
              initial:
                  existing ??
                  const AgentProfile(
                    name: '',
                    role: '',
                    tools: ['knowledge_search'],
                  ),
              catalogue: data,
            );
          },
        ),
      ],
    );
  }
}

class _AgentForm extends ConsumerStatefulWidget {
  const _AgentForm({super.key, required this.initial, required this.catalogue});
  final AgentProfile initial;
  final AgentCatalogue catalogue;

  @override
  ConsumerState<_AgentForm> createState() => _AgentFormState();
}

class _AgentFormState extends ConsumerState<_AgentForm> {
  final _formKey = GlobalKey<FormState>();
  late final _name = TextEditingController(text: widget.initial.name);
  late final _role = TextEditingController(text: widget.initial.role);
  late final _rules = TextEditingController(text: widget.initial.approvalRules);
  late final _calls = TextEditingController(
    text: '${widget.initial.dailyModelCalls}',
  );
  late final _runs = TextEditingController(text: '${widget.initial.dailyRuns}');
  final _question = TextEditingController();
  late AgentProfile _profile = widget.initial;
  bool _saving = false;
  bool _testing = false;
  AgentTestResult? _test;

  bool get _isNew => widget.initial.id.isEmpty;

  @override
  void dispose() {
    for (final controller in [_name, _role, _rules, _calls, _runs, _question]) {
      controller.dispose();
    }
    super.dispose();
  }

  AgentProfile _collect() => _profile.copyWith(
    name: _name.text.trim(),
    role: _role.text.trim(),
    approvalRules: _rules.text.trim(),
    dailyModelCalls: int.tryParse(_calls.text) ?? _profile.dailyModelCalls,
    dailyRuns: int.tryParse(_runs.text) ?? _profile.dailyRuns,
  );

  void _toggle(
    List<String> current,
    String value,
    bool on,
    AgentProfile Function(List<String>) apply,
  ) {
    final next = [...current];
    if (on) {
      if (!next.contains(value)) next.add(value);
    } else {
      next.remove(value);
    }
    setState(() => _profile = apply(next));
  }

  Future<void> _save() async {
    if (!(_formKey.currentState?.validate() ?? false)) return;
    setState(() => _saving = true);
    try {
      final saved = await ref.read(edotsClientProvider).saveAgent(_collect());
      ref.invalidate(edotsAgentsProvider);
      if (!mounted) return;
      ScaffoldMessenger.of(context)
          .showSnackBar(SnackBar(content: Text('Saved ${saved.name}.')));
      context.go('/app/edots/agents/${Uri.encodeComponent(saved.id)}');
    } on EdotsException catch (error) {
      if (error.stale) ref.invalidate(edotsAgentsProvider);
      if (mounted) showEdotsError(context, error);
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  Future<void> _delete() async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Delete ${widget.initial.name}?'),
        content: const Text(
          'eDots stops using this agent. This cannot be undone; switching it '
          'off keeps its settings instead.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Keep it'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Delete agent'),
          ),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    try {
      await ref.read(edotsClientProvider).deleteAgent(widget.initial.id);
      ref.invalidate(edotsAgentsProvider);
      if (mounted) context.go('/app/edots/agents');
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    }
  }

  Future<void> _runTest() async {
    final question = _question.text.trim();
    if (question.isEmpty) return;
    setState(() {
      _testing = true;
      _test = null;
    });
    try {
      final result = await ref
          .read(edotsClientProvider)
          .testAgent(widget.initial.id, question);
      if (mounted) setState(() => _test = result);
    } catch (error) {
      if (mounted) showEdotsError(context, error);
    } finally {
      if (mounted) setState(() => _testing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final canManage = edotsCanManage(ref);
    final catalogue = widget.catalogue;
    final builtIn = widget.initial.builtIn;
    return Form(
      key: _formKey,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          PageHeading(
            _isNew ? 'New agent' : widget.initial.name,
            subtitle: _isNew
                ? 'An agent is settings, not code. It can use only the tools '
                      'and portals you tick here.'
                : builtIn
                ? 'A built-in agent: you can change its settings or switch it '
                      'off, not delete it.'
                : 'Added by you.',
          ),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('On'),
            subtitle: const Text('eDots can hand work to this agent'),
            value: _profile.enabled,
            onChanged: canManage
                ? (value) => setState(
                    () => _profile = _profile.copyWith(enabled: value),
                  )
                : null,
          ),
          const SizedBox(height: 8),
          TextFormField(
            key: const Key('edots-agent-name'),
            controller: _name,
            // the name is the agent's key on the server: set once, when it is made
            enabled: canManage && _isNew,
            decoration: const InputDecoration(
              labelText: 'Name',
              hintText: 'For example Meesho',
            ),
            validator: (value) =>
                (value ?? '').trim().isEmpty ? 'Give the agent a name.' : null,
          ),
          const SizedBox(height: 12),
          TextFormField(
            key: const Key('edots-agent-role'),
            controller: _role,
            enabled: canManage,
            minLines: 2,
            maxLines: 5,
            decoration: const InputDecoration(
              labelText: 'Job',
              hintText: 'What it owns and what to watch for, in plain words',
            ),
            validator: (value) => (value ?? '').trim().isEmpty
                ? 'Say what this agent does.'
                : null,
          ),
          const SizedBox(height: 20),
          const SectionHeading('Tools'),
          for (final tool in catalogue.tools)
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              value: _profile.tools.contains(tool.id),
              onChanged: canManage
                  ? (on) => _toggle(
                      _profile.tools,
                      tool.id,
                      on ?? false,
                      (next) => _profile.copyWith(tools: next),
                    )
                  : null,
              title: Text(tool.name),
              subtitle: Text(
                tool.outward
                    ? '${tool.description}. Changes outside eDots wait for '
                          'your yes.'
                    : tool.description,
                style: theme.textTheme.bodySmall,
              ),
            ),
          if (catalogue.portals.isNotEmpty) ...[
            const SizedBox(height: 12),
            const SectionHeading('Portals and accounts'),
            Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                for (final portal in catalogue.portals)
                  FilterChip(
                    label: Text(portal),
                    selected: _profile.portals.contains(portal),
                    onSelected: canManage
                        ? (on) => _toggle(
                            _profile.portals,
                            portal,
                            on,
                            (next) => _profile.copyWith(portals: next),
                          )
                        : null,
                  ),
              ],
            ),
          ],
          if (catalogue.actions.isNotEmpty) ...[
            const SizedBox(height: 12),
            const SectionHeading('Runners it may start'),
            Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                for (final action in catalogue.actions)
                  FilterChip(
                    label: Text(action),
                    selected: _profile.actions.contains(action),
                    onSelected: canManage
                        ? (on) => _toggle(
                            _profile.actions,
                            action,
                            on,
                            (next) => _profile.copyWith(actions: next),
                          )
                        : null,
                  ),
              ],
            ),
          ],
          const SizedBox(height: 20),
          const SectionHeading('Model'),
          DropdownButtonFormField<String>(
            initialValue: aiTiers.contains(_profile.tier)
                ? _profile.tier
                : 'fast',
            decoration: const InputDecoration(
              labelText: 'Tier (follows your AI order)',
            ),
            items: [
              for (final tier in aiTiers)
                DropdownMenuItem(value: tier, child: Text(aiTierLabels[tier]!)),
            ],
            onChanged: canManage
                ? (value) => setState(
                    () => _profile = _profile.copyWith(tier: value ?? 'fast'),
                  )
                : null,
          ),
          const SizedBox(height: 20),
          const SectionHeading('Rules and limits'),
          TextFormField(
            controller: _rules,
            enabled: canManage,
            minLines: 1,
            maxLines: 4,
            decoration: const InputDecoration(
              labelText: 'Steps that need your yes',
              hintText: 'Outward steps always do; add any others here',
            ),
          ),
          const SizedBox(height: 12),
          Row(
            children: [
              Expanded(
                child: _NumberField(
                  controller: _calls,
                  label: 'Model calls a day',
                  enabled: canManage,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: _NumberField(
                  controller: _runs,
                  label: 'Runs a day',
                  enabled: canManage,
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Text(
            'Whatever these say: at most 4 agents at once per task, one level '
            'deep, and no agent can write memory, message anyone or approve.',
            style: theme.textTheme.bodySmall,
          ),
          const SizedBox(height: 20),
          if (canManage)
            Row(
              children: [
                if (!_isNew && !builtIn)
                  TextButton.icon(
                    onPressed: _saving ? null : _delete,
                    icon: const Icon(LucideIcons.trash2, size: 16),
                    label: const Text('Delete'),
                  ),
                const Spacer(),
                FilledButton.icon(
                  key: const Key('edots-agent-save'),
                  onPressed: _saving ? null : _save,
                  icon: const Icon(LucideIcons.save, size: 16),
                  label: Text(_isNew ? 'Create agent' : 'Save changes'),
                ),
              ],
            )
          else
            Text(
              'Only a role that can change the agent\'s settings can edit '
              'agents.',
              style: theme.textTheme.bodySmall,
            ),
          if (!_isNew) ...[
            const SizedBox(height: 28),
            const SectionHeading('Test question'),
            Text(
              'A read-only question: no runner starts and nothing outside '
              'eDots changes.',
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _question,
                    decoration: const InputDecoration(
                      hintText: 'For example "returns last week"',
                    ),
                    onSubmitted: (_) => _runTest(),
                  ),
                ),
                const SizedBox(width: 8),
                OutlinedButton(
                  onPressed: _testing ? null : _runTest,
                  child: const Text('Ask'),
                ),
              ],
            ),
            if (_testing)
              const Padding(
                padding: EdgeInsets.all(16),
                child: Center(child: CircularProgressIndicator()),
              ),
            if (_test != null) ...[
              const SizedBox(height: 12),
              Card(
                elevation: 0,
                color: theme.colorScheme.primary.withValues(alpha: .06),
                child: Padding(
                  padding: const EdgeInsets.all(14),
                  child: SelectableText(_test!.answer),
                ),
              ),
            ],
          ],
        ],
      ),
    );
  }
}

class _NumberField extends StatelessWidget {
  const _NumberField({
    required this.controller,
    required this.label,
    required this.enabled,
  });
  final TextEditingController controller;
  final String label;
  final bool enabled;

  @override
  Widget build(BuildContext context) => TextFormField(
    controller: controller,
    enabled: enabled,
    keyboardType: TextInputType.number,
    inputFormatters: [FilteringTextInputFormatter.digitsOnly],
    decoration: InputDecoration(labelText: label),
    validator: (value) {
      final number = int.tryParse(value ?? '');
      if (number == null || number < 1) return 'At least 1';
      if (number > 10000) return 'At most 10000';
      return null;
    },
  );
}
