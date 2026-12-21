// Peças visuais da tela, montadas sobre os componentes do UI SDK.
// O UI SDK cuida do comportamento e da acessibilidade; o visual (padrão Ant Design) fica em theme.css.

import type { ReactNode } from "react"
import { Button } from "@ui-sdk/react/button"
import { Field, FieldDescription, FieldLabel } from "@ui-sdk/react/field"
import { Input } from "@ui-sdk/react/input"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import { Switch, SwitchThumb } from "@ui-sdk/react/switch"
import { Textarea } from "@ui-sdk/react/textarea"

type Variant = "primary" | "default" | "dashed" | "text" | "link"

export function Btn(props: {
  children: ReactNode
  onClick?: () => void
  variant?: Variant
  size?: "small" | "middle"
  danger?: boolean
  disabled?: boolean
  loading?: boolean
  icon?: ReactNode
  title?: string
  "aria-label"?: string
}) {
  const { variant = "default", size = "middle", danger, loading, icon, children, ...rest } = props
  return (
    <Button
      type="button"
      className="btn"
      data-variant={variant}
      data-size={size}
      data-danger={danger || undefined}
      data-loading={loading || undefined}
      disabled={props.disabled || loading}
      {...rest}
    >
      {loading ? <span className="spinner" aria-hidden /> : icon}
      {children}
    </Button>
  )
}

export function Toggle(props: {
  checked: boolean
  onChange: (v: boolean) => void
  disabled?: boolean
}) {
  return (
    <Switch
      className="switch"
      checked={props.checked}
      disabled={props.disabled}
      onCheckedChange={(v) => props.onChange(v)}
    >
      <SwitchThumb className="switch-thumb" />
    </Switch>
  )
}

export function Segmented<T extends string>(props: {
  value: T
  options: { value: T; label: ReactNode }[]
  onChange: (v: T) => void
  label?: string
  block?: boolean
}) {
  return (
    <SegmentedControl
      className="segmented"
      data-block={props.block || undefined}
      aria-label={props.label}
      value={props.value}
      onValueChange={(v) => v !== null && props.onChange(v as T)}
    >
      <SegmentedControlIndicator className="segmented-indicator" />
      {props.options.map((o) => (
        <SegmentedControlItem key={o.value} value={o.value} className="segmented-item">
          {o.label}
        </SegmentedControlItem>
      ))}
    </SegmentedControl>
  )
}

export function TextInput(props: {
  value: string
  onChange: (v: string) => void
  placeholder?: string
  mono?: boolean
  type?: string
  maxLength?: number
  "aria-label"?: string
}) {
  const { onChange, mono, ...rest } = props
  return (
    <Input
      className="input"
      data-mono={mono || undefined}
      spellCheck={false}
      onValueChange={(v) => onChange(v)}
      {...rest}
    />
  )
}

export function TextArea(props: {
  value: string
  onChange: (v: string) => void
  placeholder?: string
  rows?: number
  mono?: boolean
  "aria-label"?: string
}) {
  const { onChange, mono, ...rest } = props
  return (
    <Textarea
      className="input textarea"
      data-mono={mono || undefined}
      autoResize
      onValueChange={(v) => onChange(v)}
      {...rest}
    />
  )
}

/** Linha de configuração: título e explicação à esquerda, controle à direita. */
export function Row(props: {
  title: ReactNode
  description?: ReactNode
  children: ReactNode
  stacked?: boolean
}) {
  return (
    <Field className="row" data-stacked={props.stacked || undefined}>
      <div className="row-text">
        <FieldLabel className="row-title">{props.title}</FieldLabel>
        {props.description && (
          <FieldDescription className="row-desc">{props.description}</FieldDescription>
        )}
      </div>
      <div className="row-control">{props.children}</div>
    </Field>
  )
}

export function Card(props: { title?: ReactNode; extra?: ReactNode; children: ReactNode }) {
  return (
    <section className="card">
      {(props.title || props.extra) && (
        <header className="card-head">
          <h2 className="card-title">{props.title}</h2>
          {props.extra}
        </header>
      )}
      <div className="card-body">{props.children}</div>
    </section>
  )
}

export function Tag(props: { children: ReactNode; color?: "blue" | "green" | "gold" | "default" }) {
  return (
    <span className="tag" data-color={props.color ?? "default"}>
      {props.children}
    </span>
  )
}

export function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="kbd">{children}</kbd>
}
